mod linker;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::mem;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use self::linker::Manifest;
use crate::Report;
use crate::annotation::AnnotationChange;
use crate::bank::{Bank, StagedImage};
use crate::entry::{NewEntry, Origin};
use crate::error::{BankError, FileAction, InvalidInput};
use crate::image::{ImageFormat, ImageInfo};
use crate::name::{Actor, EntryName, InvalidName, NameKind, Slug};

const MANIFEST_FILE: &str = "manifest.json";
const IMPORT_CHUNK: usize = 256;
const IMPORT_CHUNK_BYTES: usize = 64 * 1024 * 1024;
const LINK_NOT_FOLLOWED: &str = "a link is not followed, replace it with the file or folder it points to";

/// What an import does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    /// The project every batch goes into.
    pub project: Slug,
    /// The generator recorded for linked images.
    pub generator: Slug,
    /// Report what would be added, change nothing.
    pub dry_run: bool,
}

/// What an import did, or would do on a dry run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// Batches seen, one collection each.
    pub collections: u64,
    /// Images added, or that would be.
    pub added: u64,
    /// Added images linked to a job of their manifest.
    pub linked: u64,
    /// Images already in their collection under the same name.
    pub skipped: u64,
    /// Files that look like images but are not.
    pub failures: Vec<ImportFailure>,
    /// Keys dropped because they look like secrets.
    pub dropped_secrets: Vec<String>,
}

/// A file the import could not take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportFailure {
    /// The file.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

struct Batch {
    directory: PathBuf,
    collection: Slug,
}

enum ImageName {
    Named { relative: String, name: EntryName },
    Refused(String),
}

const NOT_UTF8: &str = "the file name is not valid UTF-8";

impl Bank {
    /// Imports a folder of generation batches; the folder is only read.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Input`] when the folder holds no image, and
    /// [`BankError::Io`] or [`BankError::Database`] when reading or writing
    /// fails. A file that is not a valid image is reported, not fatal.
    pub fn import(
        &self,
        root: &Path,
        options: &ImportOptions,
        actor: &Actor,
    ) -> Result<ImportReport, BankError> {
        let discovery = discover(root)?;
        if discovery.batches.is_empty() && discovery.failures.is_empty() {
            return Err(InvalidInput::NothingToImport {
                path: root.to_owned(),
            }
            .into());
        }
        let mut report = ImportReport {
            dry_run: options.dry_run,
            failures: discovery.failures,
            ..ImportReport::default()
        };
        for batch in discovery.batches {
            self.import_batch(&batch, options, actor, &mut report)?;
            report.collections = report.collections.saturating_add(1);
        }
        let mut listed = HashSet::new();
        report.dropped_secrets.retain(|key| listed.insert(key.clone()));
        Ok(report)
    }

    fn import_batch(
        &self,
        batch: &Batch,
        options: &ImportOptions,
        actor: &Actor,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let manifest_path = batch.directory.join(MANIFEST_FILE);
        if manifest_path.is_symlink() {
            return Ok(());
        }
        let manifest = match Manifest::load(&manifest_path) {
            Ok(manifest) => manifest,
            Err(error) => {
                report.failures.push(ImportFailure {
                    path: manifest_path,
                    reason: Report(&error).to_string(),
                });
                return Ok(());
            }
        };
        let existing = self.catalog.entry_names(&options.project, &batch.collection)?;
        if let Some(manifest) = &manifest {
            report
                .failures
                .extend(manifest.unlinkable().into_iter().map(|reason| ImportFailure {
                    path: manifest_path.clone(),
                    reason,
                }));
            let metadata = manifest.metadata(&mut report.dropped_secrets);
            if !options.dry_run {
                self.catalog.describe_collection(
                    &options.project,
                    &batch.collection,
                    &manifest.purpose(),
                    &metadata,
                )?;
            }
        }
        let mut chunk = Vec::with_capacity(IMPORT_CHUNK);
        for (path, named) in image_names(&batch.directory) {
            let (relative_path, name) = match named {
                ImageName::Named { relative, name } => (relative, name),
                ImageName::Refused(reason) => {
                    report.failures.push(ImportFailure { path, reason });
                    continue;
                }
            };
            if existing.contains(name.as_str()) {
                report.skipped = report.skipped.saturating_add(1);
                continue;
            }
            let generation = manifest.as_ref().and_then(|manifest| {
                manifest.generation(&relative_path, &options.generator, &mut report.dropped_secrets)
            });
            let entry = NewEntry {
                project: options.project.clone(),
                collection: batch.collection.clone(),
                name,
                origin: Origin::Imported,
                source_path: Some(path.display().to_string()),
                generation,
                annotation: AnnotationChange::default(),
            };
            if options.dry_run {
                match Self::check_image_file(&path) {
                    Ok(()) => {
                        report.added = report.added.saturating_add(1);
                        report.linked = report
                            .linked
                            .saturating_add(u64::from(entry.generation.is_some()));
                    }
                    Err(BankError::Image(refused)) => report.failures.push(ImportFailure {
                        path,
                        reason: refused.to_string(),
                    }),
                    Err(error) => return Err(error),
                }
                continue;
            }
            let staged = Self::read_image_file(&path).and_then(|bytes| {
                let image = ImageInfo::read(&bytes)?;
                Ok((bytes, image))
            });
            match staged {
                Ok((bytes, image)) => chunk.push(StagedImage { entry, image, bytes }),
                Err(BankError::Image(refused)) => report.failures.push(ImportFailure {
                    path,
                    reason: refused.to_string(),
                }),
                Err(error) => return Err(error),
            }
            if chunk_is_full(&chunk) {
                self.flush_chunk(&mut chunk, actor, report)?;
            }
        }
        self.flush_chunk(&mut chunk, actor, report)
    }

    fn flush_chunk(
        &self,
        chunk: &mut Vec<StagedImage>,
        actor: &Actor,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let staged = mem::take(chunk);
        if staged.is_empty() {
            return Ok(());
        }
        let outcomes = self.add_chunk(&staged, actor)?;
        for (item, outcome) in staged.iter().zip(outcomes) {
            if outcome.is_none() {
                report.skipped = report.skipped.saturating_add(1);
                continue;
            }
            report.added = report.added.saturating_add(1);
            if item.entry.generation.is_some() {
                report.linked = report.linked.saturating_add(1);
            }
        }
        Ok(())
    }
}

fn chunk_is_full(chunk: &[StagedImage]) -> bool {
    chunk.len() >= IMPORT_CHUNK
        || chunk.iter().map(|staged| staged.bytes.len()).sum::<usize>() >= IMPORT_CHUNK_BYTES
}

struct Discovery {
    batches: Vec<Batch>,
    failures: Vec<ImportFailure>,
}

fn discover(root: &Path) -> Result<Discovery, BankError> {
    let mut found = Discovery {
        batches: Vec::new(),
        failures: Vec::new(),
    };
    for path in linked_entries(root) {
        found.failures.push(ImportFailure {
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
            found.failures.push(ImportFailure {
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
        Err(BankError::Name(error)) => found.failures.push(ImportFailure {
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

fn image_names(directory: &Path) -> Vec<(PathBuf, ImageName)> {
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
    use super::*;
    use crate::image::fixture::png;

    fn staged(bytes: usize) -> StagedImage {
        StagedImage {
            entry: NewEntry {
                project: "pets".parse().unwrap(),
                collection: "batch".parse().unwrap(),
                name: "frame".parse().unwrap(),
                origin: Origin::Imported,
                source_path: None,
                generation: None,
                annotation: AnnotationChange::default(),
            },
            image: ImageInfo::read(&png(1, 1, 0)).unwrap(),
            bytes: vec![0; bytes],
        }
    }

    #[test]
    fn a_chunk_closes_once_it_reaches_the_byte_cap() {
        let mut chunk = vec![staged(IMPORT_CHUNK_BYTES - 1)];
        assert!(!chunk_is_full(&chunk));
        chunk.push(staged(1));
        assert!(chunk_is_full(&chunk));
    }

    #[test]
    fn a_chunk_closes_after_the_file_that_crosses_the_byte_cap() {
        let chunk = vec![staged(IMPORT_CHUNK_BYTES - 1), staged(1024)];
        assert!(chunk_is_full(&chunk));
    }

    #[test]
    fn a_chunk_closes_once_it_reaches_the_image_cap() {
        let mut chunk: Vec<StagedImage> = (1..IMPORT_CHUNK).map(|_| staged(1)).collect();
        assert!(!chunk_is_full(&chunk));
        chunk.push(staged(1));
        assert!(chunk_is_full(&chunk));
    }
}
