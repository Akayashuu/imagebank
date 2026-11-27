mod discover;
mod linker;
mod secrets;
mod tree;

use std::collections::{HashMap, HashSet};
use std::mem;
use std::path::{Path, PathBuf};

use self::discover::{Batch, ImageName, discover, image_names};
use self::linker::{IndexOverflow, Manifest};
use self::secrets::Findings;
use self::tree::Tree;
use crate::Report;
use crate::annotation::AnnotationChange;
use crate::bank::{Bank, StagedImage};
use crate::confusables::skeleton_of;
use crate::entry::{NewEntry, Origin, source_label};
use crate::error::{BankError, FileAction, InvalidInput};
use crate::file::{HeldRoot, Kind};
use crate::image::{ImageInfo, MAX_IMAGE_BYTES};
use crate::name::{Actor, Slug};
use serde::Serialize;

pub(super) const MANIFEST_FILE: &str = "manifest.json";
pub(super) const LINK_NOT_FOLLOWED: &str =
    "a link is not followed, replace it with the file or folder it points to";
const UNREADABLE_FILE: &str = "cannot read this file";
pub(super) const MANIFEST_IS_LINK: &str =
    "the manifest is a link, the batch was not imported, replace the link with the manifest file";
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
    /// Cleanup that failed after rows were stored: the leftover blobs wait for `gc` (not a failure).
    pub cleanup_failures: Vec<String>,
    /// Keys dropped outside the allowlist or redacted as secrets, counted for each manifest and image (not a failure).
    pub dropped_keys: Vec<DroppedKeys>,
}

/// A file the import could not take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportFailure {
    /// The file.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

/// How many keys were dropped and how many values redacted for one file, never their names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DroppedKeys {
    /// The manifest or image the keys were dropped for.
    pub path: PathBuf,
    /// Keys dropped outside the allowlist, with their values.
    pub dropped: u64,
    /// Values redacted as credentials, the keys kept.
    pub redacted: u64,
}

struct Intake<'a> {
    options: &'a ImportOptions,
    batch: &'a Batch,
    manifest: Option<&'a Manifest>,
    tree: &'a Tree<'a>,
}

struct Names {
    taken: HashSet<String>,
    skeletons: HashMap<String, String>,
}

impl Names {
    fn new(taken: HashSet<String>) -> Self {
        let skeletons = taken
            .iter()
            .map(|name| (skeleton_of(name), name.clone()))
            .collect();
        Self { taken, skeletons }
    }

    fn is_taken(&self, name: &str) -> bool {
        self.taken.contains(name)
    }

    fn confusable_with(&self, name: &str) -> Option<String> {
        self.skeletons.get(&skeleton_of(name)).cloned()
    }

    fn reserve(&mut self, name: &str) {
        self.taken.insert(name.to_owned());
        self.skeletons
            .entry(skeleton_of(name))
            .or_insert_with(|| name.to_owned());
    }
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
        let absolute = root
            .canonicalize()
            .map_err(BankError::io(FileAction::List, root))?;
        let held = HeldRoot::open(&absolute)?;
        self.import_within(&held, Path::new(""), options, actor)
    }

    /// Imports a folder of an admitted root; every step walks from the root.
    ///
    /// A link swapped in for a folder or a file after the root was admitted is
    /// refused, and nothing behind it is read.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Refused`] when a link is on the way to a folder the
    /// walk starts from, and otherwise the errors of [`Bank::import`].
    pub fn import_held(
        &self,
        root: &HeldRoot,
        folder: &Path,
        options: &ImportOptions,
        actor: &Actor,
    ) -> Result<ImportReport, BankError> {
        self.import_within(root, folder, options, actor)
    }

    fn import_within(
        &self,
        root: &HeldRoot,
        folder: &Path,
        options: &ImportOptions,
        actor: &Actor,
    ) -> Result<ImportReport, BankError> {
        let tree = Tree::new(root, folder);
        let discovery = discover(&tree)?;
        if discovery.batches.is_empty() && discovery.failures.is_empty() {
            return Err(InvalidInput::NothingToImport {
                path: root.path().join(folder),
            }
            .into());
        }
        let mut report = ImportReport {
            dry_run: options.dry_run,
            failures: discovery.failures,
            ..ImportReport::default()
        };
        for batch in discovery.batches {
            self.import_batch(&tree, &discovery.images, &batch, options, actor, &mut report)?;
            report.collections = report.collections.saturating_add(1);
        }
        Ok(report)
    }

    fn import_batch(
        &self,
        tree: &Tree<'_>,
        images: &[PathBuf],
        batch: &Batch,
        options: &ImportOptions,
        actor: &Actor,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let manifest_path = batch.directory.join(MANIFEST_FILE);
        if let Ok(Some(Kind::Link)) = tree.kind(&manifest_path) {
            return Ok(());
        }
        let manifest = match Manifest::load(tree, &manifest_path) {
            Ok(manifest) => manifest,
            Err(error) => {
                report.failures.push(ImportFailure {
                    path: manifest_path,
                    reason: Report(&error).to_string(),
                });
                return Ok(());
            }
        };
        let mut taken = Names::new(self.catalog.entry_names(&options.project, &batch.collection)?);
        if let Some(manifest) = &manifest {
            self.describe_batch(batch, options, &manifest_path, manifest, report)?;
        }
        let intake = Intake {
            options,
            batch,
            manifest: manifest.as_ref(),
            tree,
        };
        let mut chunk = Vec::with_capacity(IMPORT_CHUNK);
        for (path, named) in image_names(&batch.directory, images) {
            Self::import_image(&intake, &mut taken, path, named, &mut chunk, report)?;
            if chunk_is_full(&chunk) {
                self.flush_chunk(&mut chunk, actor, report)?;
            }
        }
        self.flush_chunk(&mut chunk, actor, report)
    }

    fn describe_batch(
        &self,
        batch: &Batch,
        options: &ImportOptions,
        manifest_path: &Path,
        manifest: &Manifest,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        report
            .failures
            .extend(manifest.unlinkable().into_iter().map(|reason| ImportFailure {
                path: manifest_path.to_path_buf(),
                reason,
            }));
        let mut findings = Findings::default();
        let metadata = manifest.metadata(&mut findings);
        let purpose = manifest.purpose(&mut findings);
        record_findings(report, manifest_path.to_path_buf(), &findings);
        if !options.dry_run {
            self.catalog
                .describe_collection(&options.project, &batch.collection, &purpose, &metadata)?;
        }
        Ok(())
    }

    fn import_image(
        intake: &Intake<'_>,
        taken: &mut Names,
        path: PathBuf,
        named: ImageName,
        chunk: &mut Vec<StagedImage>,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let (relative_path, name) = match named {
            ImageName::Named { relative, name } => (relative, name),
            ImageName::Refused(reason) => {
                report.failures.push(ImportFailure { path, reason });
                return Ok(());
            }
        };
        if taken.is_taken(name.as_str()) {
            report.skipped = report.skipped.saturating_add(1);
            return Ok(());
        }
        if let Some(other) = taken.confusable_with(name.as_str()) {
            let refusal = BankError::Confusable {
                project: intake.options.project.clone(),
                collection: intake.batch.collection.clone(),
                name,
                other,
            };
            report.failures.push(ImportFailure {
                path,
                reason: refusal.to_string(),
            });
            return Ok(());
        }
        let mut findings = Findings::default();
        let linked = intake.manifest.map_or(Ok(None), |manifest| {
            manifest.generation(&relative_path, &intake.options.generator, &mut findings)
        });
        record_findings(report, path.clone(), &findings);
        let generation = match linked {
            Ok(generation) => generation,
            Err(error) => {
                report.failures.push(link_failure(path, &error));
                return Ok(());
            }
        };
        let entry = NewEntry {
            project: intake.options.project.clone(),
            collection: intake.batch.collection.clone(),
            name,
            origin: Origin::Imported,
            source_path: source_label(&path),
            generation,
            annotation: AnnotationChange::default(),
        };
        let reserved = entry.name.as_str().to_owned();
        if intake.options.dry_run {
            match read_image(intake.tree, &path).and_then(|bytes| Ok(ImageInfo::read(&bytes)?)) {
                Ok(_) => {
                    taken.reserve(&reserved);
                    report.added = report.added.saturating_add(1);
                    report.linked = report
                        .linked
                        .saturating_add(u64::from(entry.generation.is_some()));
                }
                Err(BankError::Image(refused)) => report.failures.push(ImportFailure {
                    path,
                    reason: refused.to_string(),
                }),
                Err(BankError::Io { .. }) => report.failures.push(ImportFailure {
                    path,
                    reason: UNREADABLE_FILE.to_owned(),
                }),
                Err(error) => return Err(error),
            }
            return Ok(());
        }
        let staged = read_image(intake.tree, &path).and_then(|bytes| {
            let image = ImageInfo::read(&bytes)?;
            Ok((bytes, image))
        });
        match staged {
            Ok((bytes, image)) => {
                taken.reserve(&reserved);
                chunk.push(StagedImage {
                    path,
                    entry,
                    image,
                    bytes,
                });
            }
            Err(BankError::Image(refused)) => report.failures.push(ImportFailure {
                path,
                reason: refused.to_string(),
            }),
            Err(BankError::Io { .. }) => report.failures.push(ImportFailure {
                path,
                reason: UNREADABLE_FILE.to_owned(),
            }),
            Err(error) => return Err(error),
        }
        Ok(())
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
        let stored = self.add_chunk(&staged, actor)?;
        for hash in stored.leftovers {
            report
                .cleanup_failures
                .push(format!("blob {hash}: left for garbage collection"));
        }
        for (item, outcome) in staged.into_iter().zip(stored.outcomes) {
            match outcome {
                Ok(Some(_)) => {
                    report.added = report.added.saturating_add(1);
                    if item.entry.generation.is_some() {
                        report.linked = report.linked.saturating_add(1);
                    }
                }
                Ok(None) => report.skipped = report.skipped.saturating_add(1),
                Err(refusal @ BankError::Confusable { .. }) => report.failures.push(ImportFailure {
                    path: item.path,
                    reason: refusal.to_string(),
                }),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn chunk_is_full(chunk: &[StagedImage]) -> bool {
    chunk.len() >= IMPORT_CHUNK
        || chunk.iter().map(|staged| staged.bytes.len()).sum::<usize>() >= IMPORT_CHUNK_BYTES
}

fn link_failure(path: PathBuf, error: &IndexOverflow) -> ImportFailure {
    ImportFailure {
        path,
        reason: Report(error).to_string(),
    }
}

fn read_image(tree: &Tree<'_>, path: &Path) -> Result<Vec<u8>, BankError> {
    tree.read(path, u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX))
}

fn record_findings(report: &mut ImportReport, path: PathBuf, findings: &Findings) {
    if findings.dropped > 0 || findings.redacted > 0 {
        report.dropped_keys.push(DroppedKeys {
            path,
            dropped: findings.dropped,
            redacted: findings.redacted,
        });
    }
}

#[cfg(test)]
mod tests;
