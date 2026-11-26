mod linker;
mod secrets;
mod source;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use self::linker::Manifest;
use self::secrets::Findings;
use self::source::SourceError;
use crate::Report;
use crate::annotation::AnnotationChange;
use crate::bank::Bank;
use crate::entry::{NewEntry, Origin};
use crate::error::{BankError, FileAction, InvalidInput};
use crate::name::{Actor, EntryName, InvalidName, Slug};

const MANIFEST_FILE: &str = "manifest.json";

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
    /// Files that look like images but are not, and links that were not followed.
    pub failures: Vec<ImportFailure>,
    /// Keys dropped, and keys whose text held a credential that was redacted.
    pub dropped_secrets: Vec<String>,
    /// Keys dropped per file, counted for each manifest and image (not a failure).
    pub dropped_keys: Vec<DroppedKeys>,
}

/// How many manifest keys were dropped for one file, its path relative to the import folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DroppedKeys {
    /// The manifest or image the keys were dropped for.
    pub path: PathBuf,
    /// Keys dropped outside the allowlist, with their values.
    pub count: u64,
}

/// A file the import could not take, its path relative to the import folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportFailure {
    /// The file, relative to the folder that was imported.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

struct Batch {
    directory: PathBuf,
    relative: PathBuf,
    collection: Slug,
}

impl Bank {
    /// Imports a folder of generation batches; the folder is only read, and no link in it is followed.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Input`] when the folder holds no image, and
    /// [`BankError::Io`] or [`BankError::Database`] when reading or writing
    /// fails. A file that is not a valid image, or a link, is reported, not fatal.
    pub fn import(
        &self,
        root: &Path,
        options: &ImportOptions,
        actor: &Actor,
    ) -> Result<ImportReport, BankError> {
        let base = root
            .canonicalize()
            .map_err(BankError::io(FileAction::List, root))?;
        let mut report = ImportReport {
            dry_run: options.dry_run,
            ..ImportReport::default()
        };
        let batches = discover(&base, &mut report.failures)?;
        if batches.is_empty() && report.failures.is_empty() {
            return Err(InvalidInput::NothingToImport {
                path: root.to_owned(),
            }
            .into());
        }
        for batch in batches {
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
        let manifest = match Manifest::load(&batch.directory.join(MANIFEST_FILE)) {
            Ok(manifest) => manifest,
            Err(error) => {
                report.failures.push(ImportFailure {
                    path: batch.relative.join(MANIFEST_FILE),
                    reason: Report(&error).to_string(),
                });
                return Ok(());
            }
        };
        let existing = self.catalog.entry_names(&options.project, &batch.collection)?;
        if let Some(manifest) = &manifest
            && !options.dry_run
        {
            let mut findings = Findings::default();
            let metadata = manifest.metadata(&mut findings);
            let purpose = manifest.purpose(&mut findings);
            record_findings(report, batch.relative.join(MANIFEST_FILE), &findings);
            self.catalog
                .describe_collection(&options.project, &batch.collection, &purpose, &metadata)?;
        }
        let scan = source::scan(&batch.directory);
        for link in &scan.links {
            report.failures.push(ImportFailure {
                path: batch.relative.join(link),
                reason: Report(&SourceError::Link).to_string(),
            });
        }
        for (relative_path, name) in image_names(scan.images) {
            let name = match name {
                Ok(name) => name,
                Err(error) => {
                    report.failures.push(ImportFailure {
                        path: batch.relative.join(&relative_path),
                        reason: Report(&error).to_string(),
                    });
                    continue;
                }
            };
            if existing.contains(name.as_str()) {
                report.skipped = report.skipped.saturating_add(1);
                continue;
            }
            let mut findings = Findings::default();
            let generation = manifest
                .as_ref()
                .and_then(|manifest| manifest.generation(&relative_path, &options.generator, &mut findings));
            record_findings(report, batch.relative.join(&relative_path), &findings);
            if generation.is_some() {
                report.linked = report.linked.saturating_add(1);
            }
            report.added = report.added.saturating_add(1);
            if options.dry_run {
                continue;
            }
            let path = batch.directory.join(&relative_path);
            let entry = NewEntry {
                project: options.project.clone(),
                collection: batch.collection.clone(),
                name,
                origin: Origin::Imported,
                source_path: Some(batch.relative.join(&relative_path).display().to_string()),
                generation,
                annotation: AnnotationChange::default(),
            };
            let added = Self::read_image_file(&path).and_then(|bytes| self.add(&bytes, &entry, actor));
            if let Err(BankError::Image(refused)) = added {
                report.added = report.added.saturating_sub(1);
                report.failures.push(ImportFailure {
                    path: batch.relative.join(&relative_path),
                    reason: refused.to_string(),
                });
            } else {
                added?;
            }
        }
        Ok(())
    }
}

fn discover(base: &Path, refused: &mut Vec<ImportFailure>) -> Result<Vec<Batch>, BankError> {
    if source::is_present(&base.join(MANIFEST_FILE)) {
        return Ok(vec![batch_of(base, PathBuf::new())?]);
    }
    let listing = fs::read_dir(base).map_err(BankError::io(FileAction::List, base))?;
    let mut directories = Vec::new();
    for entry in listing {
        let entry = entry.map_err(BankError::io(FileAction::List, base))?;
        let file_type = entry
            .file_type()
            .map_err(BankError::io(FileAction::List, entry.path()))?;
        let relative = PathBuf::from(entry.file_name());
        if file_type.is_symlink() {
            refused.push(ImportFailure {
                path: relative,
                reason: Report(&SourceError::Link).to_string(),
            });
        } else if file_type.is_dir() && source::holds_images(&base.join(&relative)) {
            directories.push(relative);
        }
    }
    directories.sort();
    if directories.is_empty() && source::holds_images(base) {
        return Ok(vec![batch_of(base, PathBuf::new())?]);
    }
    directories
        .into_iter()
        .map(|relative| batch_of(&base.join(&relative), relative))
        .collect()
}

fn batch_of(directory: &Path, relative: PathBuf) -> Result<Batch, BankError> {
    let canonical = directory
        .canonicalize()
        .map_err(BankError::io(FileAction::Read, directory))?;
    let folder_name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Batch {
        collection: Slug::normalize(&folder_name)?,
        directory: directory.to_owned(),
        relative,
    })
}

fn image_names(relative_paths: Vec<String>) -> Vec<(String, Result<EntryName, InvalidName>)> {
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

fn without_extension(path: &str) -> &str {
    path.rsplit_once('.').map_or(path, |(rest, _)| rest)
}

fn stem_of(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    without_extension(file_name)
}

fn record_findings(report: &mut ImportReport, path: PathBuf, findings: &Findings) {
    if !findings.dropped.is_empty() {
        report.dropped_keys.push(DroppedKeys {
            path,
            count: u64::try_from(findings.dropped.len()).unwrap_or(u64::MAX),
        });
    }
    report.dropped_secrets.extend(findings.names());
}
