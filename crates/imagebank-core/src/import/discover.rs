use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};
use std::vec;

use super::tree::Tree;
use super::{ImportFailure, ImportReport, LINK_NOT_FOLLOWED, MANIFEST_FILE, MANIFEST_IS_LINK};
use crate::Report;
use crate::error::{BankError, InvalidInput, Refusal};
use crate::file::{Entry, Kind};
use crate::image::ImageFormat;
use crate::name::{EntryName, InvalidName, NameKind, Slug};

const NOT_UTF8: &str = "the file name is not valid UTF-8";
const MAX_DEPTH: usize = 64;
const MAX_SCANNED_ENTRIES: usize = 200_000;

pub(super) struct Batch {
    pub(super) directory: PathBuf,
    pub(super) collection: Slug,
    pub(super) images: Vec<BatchImage>,
}

pub(super) struct BatchImage {
    path: PathBuf,
    within: PathBuf,
}

impl BatchImage {
    fn in_root_batch(path: PathBuf) -> Self {
        Self {
            within: path.clone(),
            path,
        }
    }

    fn in_folder_batch(path: PathBuf) -> Self {
        Self {
            within: path.components().skip(1).collect(),
            path,
        }
    }

    fn all_in_root_batch(paths: Vec<PathBuf>) -> Vec<Self> {
        paths.into_iter().map(Self::in_root_batch).collect()
    }
}

pub(super) enum ImageName {
    Named { relative: String, name: EntryName },
    Refused(String),
}

pub(super) struct Discovery {
    pub(super) batches: Vec<Batch>,
    pub(super) report: ImportReport,
}

#[derive(Default)]
struct ImagesByFolder {
    at_root: Vec<PathBuf>,
    in_folders: BTreeMap<OsString, Vec<BatchImage>>,
}

impl ImagesByFolder {
    fn grouped(images: Vec<PathBuf>) -> Self {
        let mut index = Self::default();
        for image in images {
            match top_folder_of(&image) {
                Some(folder) => index
                    .in_folders
                    .entry(folder)
                    .or_default()
                    .push(BatchImage::in_folder_batch(image)),
                None => index.at_root.push(image),
            }
        }
        index
    }
}

fn top_folder_of(image: &Path) -> Option<OsString> {
    let mut components = image.components();
    let first = components.next()?;
    components.next()?;
    match first {
        Component::Normal(name) => Some(name.to_owned()),
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
    }
}

#[derive(Default)]
struct Scan {
    links: Vec<PathBuf>,
    images: Vec<PathBuf>,
    report: ImportReport,
}

struct Level {
    folder: OwnedFd,
    relative: PathBuf,
    entries: vec::IntoIter<Entry>,
}

pub(super) fn discover(tree: &Tree<'_>) -> Result<Discovery, BankError> {
    let mut scan = Scan::default();
    walk(tree, &mut scan)?;
    let mut report = scan.report;
    for path in scan.links {
        report.refuse(ImportFailure {
            reason: link_reason(&path).to_owned(),
            path,
        });
    }
    let mut found = Discovery {
        batches: Vec::new(),
        report,
    };
    if is_file(tree, Path::new(MANIFEST_FILE))? {
        push_batch(
            &mut found,
            Path::new(""),
            BatchImage::all_in_root_batch(scan.images),
            tree,
        )?;
        return Ok(found);
    }
    let index = ImagesByFolder::grouped(scan.images);
    if index.in_folders.is_empty() {
        if !index.at_root.is_empty() {
            push_batch(
                &mut found,
                Path::new(""),
                BatchImage::all_in_root_batch(index.at_root),
                tree,
            )?;
        }
        return Ok(found);
    }
    for image in index.at_root {
        found.report.refuse(ImportFailure {
            path: image,
            reason: "an image at the root is not in a batch folder, move it into one".to_owned(),
        });
    }
    for (folder, images) in index.in_folders {
        push_batch(&mut found, Path::new(&folder), images, tree)?;
    }
    Ok(found)
}

fn folder_failure_reason(error: &BankError) -> String {
    if let BankError::Io { source, .. } = error {
        return format!("cannot read this folder: {}", source.kind());
    }
    if let BankError::Refused {
        refusal: Refusal::Link,
        ..
    } = error
    {
        return LINK_NOT_FOLLOWED.to_owned();
    }
    if let BankError::Refused { refusal, .. } = error {
        return format!("the folder is refused, it {refusal}");
    }
    "cannot read this folder".to_owned()
}

fn link_reason(path: &Path) -> &'static str {
    if path.file_name() == Some(OsStr::new(MANIFEST_FILE)) {
        MANIFEST_IS_LINK
    } else {
        LINK_NOT_FOLLOWED
    }
}

fn walk(tree: &Tree<'_>, scan: &mut Scan) -> Result<(), BankError> {
    let mut stack = vec![open_level(tree, tree.open_folder()?, PathBuf::new())?];
    let mut seen: usize = 0;
    loop {
        let depth = stack.len();
        let Some(top) = stack.last_mut() else {
            return Ok(());
        };
        let Some(entry) = top.entries.next() else {
            stack.pop();
            continue;
        };
        seen = seen.saturating_add(1);
        if seen > MAX_SCANNED_ENTRIES {
            return Err(InvalidInput::ScanTooLarge {
                limit: MAX_SCANNED_ENTRIES,
            }
            .into());
        }
        let path = top.relative.join(&entry.name);
        match entry.kind {
            Kind::Link => scan.links.push(path),
            Kind::Folder if depth > MAX_DEPTH => scan.report.refuse(ImportFailure {
                path,
                reason: format!("folders nested more than {MAX_DEPTH} levels deep are not scanned"),
            }),
            Kind::Folder => {
                let child = tree
                    .open_child(&top.folder, &entry.name, &path)
                    .and_then(|folder| open_level(tree, folder, path.clone()));
                match child {
                    Ok(level) => stack.push(level),
                    Err(error) => scan.report.refuse(ImportFailure {
                        path,
                        reason: folder_failure_reason(&error),
                    }),
                }
            }
            Kind::File if is_image(&entry) => scan.images.push(path),
            Kind::File | Kind::Other => {}
        }
    }
}

fn open_level(tree: &Tree<'_>, folder: OwnedFd, relative: PathBuf) -> Result<Level, BankError> {
    let entries = tree.list(&folder, &relative)?;
    Ok(Level {
        folder,
        relative,
        entries: entries.into_iter(),
    })
}

fn is_image(entry: &Entry) -> bool {
    ImageFormat::has_image_extension(&entry.name.to_string_lossy())
}

fn is_file(tree: &Tree<'_>, relative: &Path) -> Result<bool, BankError> {
    Ok(tree.kind(relative)? == Some(Kind::File))
}

fn push_batch(
    found: &mut Discovery,
    directory: &Path,
    images: Vec<BatchImage>,
    tree: &Tree<'_>,
) -> Result<(), BankError> {
    let folder_name = if directory.as_os_str().is_empty() {
        tree.folder_name()
    } else {
        directory.file_name()
    };
    match batch_of(directory, folder_name, images) {
        Ok(batch) => found.batches.push(batch),
        Err(BankError::Name(error)) => found.report.refuse(ImportFailure {
            path: directory.to_owned(),
            reason: Report(&error).to_string(),
        }),
        Err(error) => return Err(error),
    }
    Ok(())
}

fn batch_of(
    directory: &Path,
    folder_name: Option<&OsStr>,
    images: Vec<BatchImage>,
) -> Result<Batch, BankError> {
    let name = folder_name
        .and_then(OsStr::to_str)
        .ok_or(InvalidName::NotUtf8 { kind: NameKind::Slug })?;
    Ok(Batch {
        collection: Slug::normalize(name)?,
        directory: directory.to_owned(),
        images,
    })
}

pub(super) fn image_names(batch: &Batch) -> Vec<(PathBuf, ImageName)> {
    let mut found = Vec::new();
    let mut refused = Vec::new();
    for image in &batch.images {
        match slash_path(&image.within) {
            Some(relative) => found.push((image.path.clone(), relative)),
            None => refused.push((image.path.clone(), ImageName::Refused(NOT_UTF8.to_owned()))),
        }
    }
    let mut named = name_images(&found);
    named.extend(refused);
    named
}

fn name_images(found: &[(PathBuf, String)]) -> Vec<(PathBuf, ImageName)> {
    let relative_paths: Vec<&str> = found.iter().map(|(_, relative)| relative.as_str()).collect();
    let mut stem_counts: HashMap<&str, usize> = HashMap::new();
    for path in &relative_paths {
        let count = stem_counts.entry(stem_of(path)).or_default();
        *count = count.saturating_add(1);
    }
    let bases: Vec<String> = relative_paths
        .iter()
        .map(|path| {
            let stem = stem_of(path);
            if stem_counts.get(stem).copied().unwrap_or_default() > 1 {
                without_extension(path).replace('/', ":")
            } else {
                stem.to_owned()
            }
        })
        .collect();
    let mut base_counts: HashMap<&str, usize> = HashMap::new();
    for base in &bases {
        let count = base_counts.entry(base.as_str()).or_default();
        *count = count.saturating_add(1);
    }
    let mut taken = HashSet::new();
    let mut named = Vec::with_capacity(found.len());
    for ((path, relative), base) in found.iter().zip(&bases) {
        let text = if base_counts.get(base.as_str()).copied().unwrap_or_default() > 1 {
            format!("{base}:{}", extension_of(relative))
        } else {
            base.clone()
        };
        let text = unused_text(&text, &taken);
        taken.insert(text.clone());
        let image = match text.parse::<EntryName>() {
            Ok(name) => ImageName::Named {
                relative: relative.clone(),
                name,
            },
            Err(error) => ImageName::Refused(Report(&error).to_string()),
        };
        named.push((path.clone(), image));
    }
    named
}

fn unused_text(text: &str, taken: &HashSet<String>) -> String {
    let mut candidate = text.to_owned();
    let mut counter: u64 = 2;
    while taken.contains(&candidate) {
        candidate = format!("{text}:{counter}");
        counter = counter.saturating_add(1);
    }
    candidate
}

fn extension_of(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    file_name.rsplit_once('.').map_or("", |(_, extension)| extension)
}

fn slash_path(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_owned()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {}
        }
    }
    Some(parts.join("/"))
}

fn without_extension(path: &str) -> &str {
    path.rsplit_once('.').map_or(path, |(rest, _)| rest)
}

fn stem_of(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    without_extension(file_name)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::discover;
    use crate::HeldRoot;
    use crate::import::report::MAX_LISTED;
    use crate::import::tree::Tree;

    #[test]
    fn a_flood_of_refused_images_at_the_root_is_capped_at_the_source() {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join("batch")).unwrap();
        fs::write(root.join("batch").join("ok.png"), b"x").unwrap();
        for index in 0..MAX_LISTED + 100 {
            fs::write(root.join(format!("bad{index}.png")), b"x").unwrap();
        }
        let held = HeldRoot::open(root).unwrap();
        let found = discover(&Tree::new(&held, Path::new(""))).unwrap();
        assert_eq!(found.report.failures().len(), MAX_LISTED);
        assert_eq!(found.report.failures_omitted, 100);
    }
}
