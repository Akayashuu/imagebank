use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use super::{ImportFailure, ImportReport, LINK_NOT_FOLLOWED, MANIFEST_FILE};
use crate::Report;
use crate::error::{BankError, FileAction};
use crate::image::ImageFormat;
use crate::name::{EntryName, InvalidName, NameKind, Slug};

const NOT_UTF8: &str = "the file name is not valid UTF-8";

pub(super) struct Batch {
    pub(super) directory: PathBuf,
    pub(super) collection: Slug,
}

pub(super) enum ImageName {
    Named { relative: String, name: EntryName },
    Refused(String),
}

pub(super) struct Discovery {
    pub(super) batches: Vec<Batch>,
    pub(super) report: ImportReport,
}

pub(super) fn discover(root: &Path) -> Result<Discovery, BankError> {
    let mut found = Discovery {
        batches: Vec::new(),
        report: ImportReport::default(),
    };
    for path in linked_entries(root) {
        found.report.refuse(ImportFailure {
            path,
            reason: LINK_NOT_FOLLOWED.to_owned(),
        });
    }
    let canonical = root
        .canonicalize()
        .map_err(BankError::io(FileAction::List, root))?;
    if canonical.join(MANIFEST_FILE).is_file() {
        push_batch(&mut found, &canonical)?;
        return Ok(found);
    }
    let listing = fs::read_dir(root).map_err(BankError::io(FileAction::List, root))?;
    let mut directories = Vec::new();
    for entry in listing {
        let entry = entry.map_err(BankError::io(FileAction::List, root))?;
        let kind = entry.file_type().map_err(BankError::io(FileAction::List, root))?;
        let path = entry.path();
        if kind.is_dir() && holds_images(&path) {
            directories.push(path);
        }
    }
    directories.sort();
    if !directories.is_empty() {
        for path in image_files(root).filter(|path| path.parent() == Some(root)) {
            found.report.refuse(ImportFailure {
                path,
                reason: "an image at the root is not in a batch folder, move it into one".to_owned(),
            });
        }
    }
    if directories.is_empty() && holds_images(root) {
        directories.push(canonical);
    }
    for directory in &directories {
        push_batch(&mut found, directory)?;
    }
    Ok(found)
}

fn push_batch(found: &mut Discovery, directory: &Path) -> Result<(), BankError> {
    match batch_of(directory) {
        Ok(batch) => found.batches.push(batch),
        Err(BankError::Name(error)) => found.report.refuse(ImportFailure {
            path: directory.to_owned(),
            reason: Report(&error).to_string(),
        }),
        Err(error) => return Err(error),
    }
    Ok(())
}

fn batch_of(directory: &Path) -> Result<Batch, BankError> {
    let folder_name = directory
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or(InvalidName::NotUtf8 { kind: NameKind::Slug })?;
    Ok(Batch {
        collection: Slug::normalize(folder_name)?,
        directory: directory.to_owned(),
    })
}

fn image_files(directory: &Path) -> impl Iterator<Item = PathBuf> {
    WalkDir::new(directory)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| ImageFormat::has_image_extension(&entry.file_name().to_string_lossy()))
        .map(walkdir::DirEntry::into_path)
}

fn linked_entries(root: &Path) -> impl Iterator<Item = PathBuf> {
    WalkDir::new(root)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(walkdir::DirEntry::path_is_symlink)
        .map(walkdir::DirEntry::into_path)
}

fn holds_images(directory: &Path) -> bool {
    image_files(directory).next().is_some()
}

pub(super) fn image_names(directory: &Path) -> Vec<(PathBuf, ImageName)> {
    let mut found = Vec::new();
    let mut refused = Vec::new();
    for path in image_files(directory) {
        match path.strip_prefix(directory).ok().and_then(slash_path) {
            Some(relative) => found.push((path, relative)),
            None => refused.push((path, ImageName::Refused(NOT_UTF8.to_owned()))),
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

    use tempfile::TempDir;

    use super::discover;
    use crate::import::report::MAX_LISTED;

    #[test]
    fn a_flood_of_refused_images_at_the_root_is_capped_at_the_source() {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join("batch")).unwrap();
        fs::write(root.join("batch").join("ok.png"), b"x").unwrap();
        for index in 0..MAX_LISTED + 100 {
            fs::write(root.join(format!("bad{index}.png")), b"x").unwrap();
        }
        let found = discover(root).unwrap();
        assert_eq!(found.report.failures.len(), MAX_LISTED);
        assert_eq!(found.report.failures_omitted, 100);
    }
}
