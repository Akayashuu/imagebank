mod linker;

use std::collections::{HashMap, HashSet};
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
use crate::name::{Actor, EntryName, InvalidName, Slug};

const MANIFEST_FILE: &str = "manifest.json";
const IMPORT_CHUNK: usize = 256;
const IMPORT_CHUNK_BYTES: usize = 64 * 1024 * 1024;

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
        let batches = discover(root)?;
        if batches.is_empty() {
            return Err(InvalidInput::NothingToImport {
                path: root.to_owned(),
            }
            .into());
        }
        let mut report = ImportReport {
            dry_run: options.dry_run,
            ..ImportReport::default()
        };
        for batch in batches {
            self.import_batch(&batch, options, actor, &mut report)?;
            report.collections = report.collections.saturating_add(1);
        }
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
        }
        if let Some(manifest) = &manifest
            && !options.dry_run
        {
            let metadata = manifest.metadata(&mut report.dropped_secrets);
            self.catalog.describe_collection(
                &options.project,
                &batch.collection,
                &manifest.purpose(),
                &metadata,
            )?;
        }
        let mut chunk = Vec::with_capacity(IMPORT_CHUNK);
        for (relative_path, name) in image_names(&batch.directory) {
            let name = match name {
                Ok(name) => name,
                Err(error) => {
                    report.failures.push(ImportFailure {
                        path: batch.directory.join(&relative_path),
                        reason: Report(&error).to_string(),
                    });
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
            if options.dry_run {
                report.added = report.added.saturating_add(1);
                if generation.is_some() {
                    report.linked = report.linked.saturating_add(1);
                }
                continue;
            }
            let path = batch.directory.join(&relative_path);
            let entry = NewEntry {
                project: options.project.clone(),
                collection: batch.collection.clone(),
                name,
                origin: Origin::Imported,
                source_path: Some(path.display().to_string()),
                generation,
                annotation: AnnotationChange::default(),
            };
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

fn discover(root: &Path) -> Result<Vec<Batch>, BankError> {
    if root.join(MANIFEST_FILE).is_file() {
        return Ok(vec![batch_of(root)?]);
    }
    let listing = fs::read_dir(root).map_err(BankError::io(FileAction::List, root))?;
    let mut directories = Vec::new();
    for entry in listing {
        let path = entry.map_err(BankError::io(FileAction::List, root))?.path();
        if path.is_dir() && holds_images(&path) {
            directories.push(path);
        }
    }
    directories.sort();
    if directories.is_empty() && holds_images(root) {
        directories.push(root.to_owned());
    }
    directories.iter().map(|directory| batch_of(directory)).collect()
}

fn batch_of(directory: &Path) -> Result<Batch, BankError> {
    let canonical = directory
        .canonicalize()
        .map_err(BankError::io(FileAction::Read, directory))?;
    let folder_name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Batch {
        collection: Slug::normalize(&folder_name)?,
        directory: canonical,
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

fn holds_images(directory: &Path) -> bool {
    image_files(directory).next().is_some()
}

fn image_names(directory: &Path) -> Vec<(String, Result<EntryName, InvalidName>)> {
    let relative_paths: Vec<String> = image_files(directory)
        .filter_map(|path| path.strip_prefix(directory).ok().map(slash_path))
        .collect();
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for path in &relative_paths {
        let count = stem_counts.entry(stem_of(path).to_owned()).or_default();
        *count = count.saturating_add(1);
    }
    let mut seen = HashSet::new();
    let mut named = Vec::with_capacity(relative_paths.len());
    for path in relative_paths {
        let stem = stem_of(&path);
        let text = if stem_counts.get(stem).copied().unwrap_or_default() > 1 {
            without_extension(&path).replace('/', ":")
        } else {
            stem.to_owned()
        };
        match text.parse::<EntryName>() {
            Ok(name) => {
                if seen.insert(name.clone()) {
                    named.push((path, Ok(name)));
                }
            }
            Err(error) => named.push((path, Err(error))),
        }
    }
    named
}

fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect::<Vec<_>>()
        .join("/")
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
