mod discover;
mod linker;
mod report;
pub(crate) mod secrets;
mod tree;

use std::collections::{HashMap, HashSet};
use std::io;
use std::mem;
use std::path::{Path, PathBuf};

use self::discover::{Batch, ImageName, discover, image_names};
pub(crate) use self::linker::ScrubbedGeneration;
use self::linker::{IndexOverflow, Linking, Manifest};
pub use self::report::{DroppedKeys, ImportFailure, ImportReport};
use self::secrets::Redaction;
use self::tree::Tree;
use crate::annotation::AnnotationChange;
use crate::author::Author;
use crate::bank::{Bank, ScrubbedEntry, StagedImage};
use crate::confusables::skeleton_of;
use crate::entry::{NewEntry, Origin, source_label};
use crate::error::{BankError, FileAction, InvalidInput};
use crate::file::{HeldRoot, Kind};
use crate::image::{ImageInfo, MAX_IMAGE_BYTES};
use crate::name::Slug;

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
    pub fn import<'actor>(
        &self,
        root: &Path,
        options: &ImportOptions,
        author: impl Into<Author<'actor>>,
    ) -> Result<ImportReport, BankError> {
        let absolute = root
            .canonicalize()
            .map_err(BankError::io(FileAction::List, root))?;
        if !absolute.is_dir() {
            return Err(BankError::io(FileAction::List, root)(io::Error::from(
                io::ErrorKind::NotADirectory,
            )));
        }
        let held = HeldRoot::open(&absolute)?;
        self.import_within(&held, Path::new(""), options, author.into())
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
    pub fn import_held<'actor>(
        &self,
        root: &HeldRoot,
        folder: &Path,
        options: &ImportOptions,
        author: impl Into<Author<'actor>>,
    ) -> Result<ImportReport, BankError> {
        self.import_within(root, folder, options, author.into())
    }

    fn import_within(
        &self,
        root: &HeldRoot,
        folder: &Path,
        options: &ImportOptions,
        author: Author<'_>,
    ) -> Result<ImportReport, BankError> {
        let tree = Tree::new(root, folder);
        let discovery = discover(&tree)?;
        if discovery.batches.is_empty() && !discovery.report.has_refusals() {
            return Err(InvalidInput::NothingToImport {
                path: root.path().join(folder).into(),
            }
            .into());
        }
        let mut report = discovery.report;
        report.dry_run = options.dry_run;
        for batch in discovery.batches {
            let added_before = report.added;
            self.import_batch(&tree, &batch, options, author, &mut report)?;
            if report.added > added_before {
                report.collections = report.collections.saturating_add(1);
            }
        }
        Ok(report)
    }

    fn import_batch(
        &self,
        tree: &Tree<'_>,
        batch: &Batch,
        options: &ImportOptions,
        author: Author<'_>,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let manifest_path = batch.directory.join(MANIFEST_FILE);
        if let Ok(Some(Kind::Link)) = tree.kind(&manifest_path) {
            return Ok(());
        }
        let manifest = match Manifest::load(tree, &manifest_path) {
            Ok(manifest) => manifest,
            Err(error) => {
                report.refuse(ImportFailure {
                    path: manifest_path,
                    reason: error.rebased(tree.base(), Path::new(".")).to_string(),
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
        let mut chunk = Chunk::default();
        for (path, named) in image_names(batch) {
            Self::import_image(&intake, &mut taken, path, named, &mut chunk, report);
            if chunk.is_full() {
                self.flush_chunk(&mut chunk, author, report)?;
            }
        }
        self.flush_chunk(&mut chunk, author, report)
    }

    fn describe_batch(
        &self,
        batch: &Batch,
        options: &ImportOptions,
        manifest_path: &Path,
        manifest: &Manifest,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        for reason in manifest.unlinkable() {
            report.refuse(ImportFailure {
                path: manifest_path.to_path_buf(),
                reason,
            });
        }
        for reason in manifest.refused_jobs() {
            report.refuse(ImportFailure {
                path: manifest_path.to_path_buf(),
                reason,
            });
        }
        let mut findings = Redaction::default();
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
        chunk: &mut Chunk,
        report: &mut ImportReport,
    ) {
        let (relative_path, name) = match named {
            ImageName::Named { relative, name } => (relative, name),
            ImageName::Refused(reason) => {
                report.refuse(ImportFailure { path, reason });
                return;
            }
        };
        if taken.is_taken(name.as_str()) {
            report.skipped = report.skipped.saturating_add(1);
            return;
        }
        if let Some(other) = taken.confusable_with(name.as_str()) {
            let refusal = BankError::Confusable {
                project: intake.options.project.clone(),
                collection: intake.batch.collection.clone(),
                name,
                other,
            };
            report.refuse(ImportFailure {
                path,
                reason: refusal.to_string(),
            });
            return;
        }
        let mut findings = Redaction::default();
        let linked = intake.manifest.map_or(Ok(Linking::Unlinked), |manifest| {
            manifest.generation(&relative_path, &intake.options.generator, &mut findings)
        });
        record_findings(report, path.clone(), &findings);
        let generation = match linked {
            Ok(Linking::Linked(generation)) => Some(generation),
            Ok(Linking::Unlinked) => None,
            Ok(Linking::Refused(reason)) => {
                report.refuse(ImportFailure { path, reason });
                return;
            }
            Err(error) => {
                report.refuse(link_failure(path, &error));
                return;
            }
        };
        let staged_entry = ScrubbedEntry::with_generation(
            NewEntry {
                project: intake.options.project.clone(),
                collection: intake.batch.collection.clone(),
                name,
                origin: Origin::Imported,
                source_path: source_label(&path),
                generation: None,
                annotation: AnnotationChange::default(),
            },
            generation,
        );
        let entry = staged_entry.entry();
        if let Err(refused) = entry.check_text_limits() {
            report.refuse(ImportFailure {
                path,
                reason: refused.to_string(),
            });
            return;
        }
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
                Err(error) => report.refuse(ImportFailure {
                    path,
                    reason: image_refusal(&error),
                }),
            }
            return;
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
                    entry: staged_entry,
                    image,
                    bytes,
                });
            }
            Err(error) => report.refuse(ImportFailure {
                path,
                reason: image_refusal(&error),
            }),
        }
    }

    fn flush_chunk(
        &self,
        chunk: &mut Chunk,
        author: Author<'_>,
        report: &mut ImportReport,
    ) -> Result<(), BankError> {
        let staged = chunk.take();
        if staged.is_empty() {
            return Ok(());
        }
        let stored = self.add_chunk(&staged, author)?;
        for hash in stored.leftovers {
            report.leave_for_gc(format!("blob {hash}: left for garbage collection"));
        }
        for (item, outcome) in staged.into_iter().zip(stored.outcomes) {
            match outcome {
                Ok(Some(_)) => {
                    report.added = report.added.saturating_add(1);
                    if item.entry.entry().generation.is_some() {
                        report.linked = report.linked.saturating_add(1);
                    }
                }
                Ok(None) => report.skipped = report.skipped.saturating_add(1),
                Err(refusal @ BankError::Confusable { .. }) => report.refuse(ImportFailure {
                    path: item.path,
                    reason: refusal.to_string(),
                }),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Chunk {
    images: Vec<StagedImage>,
    bytes: usize,
}

impl Chunk {
    fn push(&mut self, staged: StagedImage) {
        self.bytes = self.bytes.saturating_add(staged.bytes.len());
        self.images.push(staged);
    }

    fn is_full(&self) -> bool {
        self.images.len() >= IMPORT_CHUNK || self.bytes >= IMPORT_CHUNK_BYTES
    }

    fn take(&mut self) -> Vec<StagedImage> {
        self.bytes = 0;
        mem::take(&mut self.images)
    }
}

fn link_failure(path: PathBuf, error: &IndexOverflow) -> ImportFailure {
    ImportFailure {
        path,
        reason: error.to_string(),
    }
}

fn image_refusal(error: &BankError) -> String {
    if let BankError::Io { .. } = error {
        return UNREADABLE_FILE.to_owned();
    }
    error.import_reason()
}

fn read_image(tree: &Tree<'_>, path: &Path) -> Result<Vec<u8>, BankError> {
    tree.read(path, u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX))
}

fn record_findings(report: &mut ImportReport, path: PathBuf, findings: &Redaction) {
    if findings.dropped > 0 || findings.redacted > 0 {
        report.drop_keys(DroppedKeys {
            path,
            dropped: findings.dropped,
            redacted: findings.redacted,
        });
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod walk_tests;
