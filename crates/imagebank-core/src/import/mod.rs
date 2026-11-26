mod linker;
mod secrets;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use self::linker::Manifest;
use self::secrets::Findings;
use crate::Report;
use crate::annotation::AnnotationChange;
use crate::bank::Bank;
use crate::confusables::skeleton_of;
use crate::entry::{NewEntry, Origin};
use crate::error::{BankError, FileAction, InvalidInput};
use crate::image::ImageFormat;
use crate::name::{Actor, EntryName, InvalidName, NameKind, Slug};

const MANIFEST_FILE: &str = "manifest.json";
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
        let base = root
            .canonicalize()
            .map_err(BankError::io(FileAction::List, root))?;
        let discovery = discover(&base)?;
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
            self.import_batch(&batch, options, actor, &base, &mut report)?;
            report.collections = report.collections.saturating_add(1);
        }
        for failure in &mut report.failures {
            failure.path = relative_to(&failure.path, &base);
        }
        for dropped in &mut report.dropped_keys {
            dropped.path = relative_to(&dropped.path, &base);
        }
        Ok(report)
    }

    fn import_batch(
        &self,
        batch: &Batch,
        options: &ImportOptions,
        actor: &Actor,
        base: &Path,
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
        let mut existing = self.catalog.entry_names(&options.project, &batch.collection)?;
        let mut keys: HashMap<String, String> = existing
            .iter()
            .map(|name| (skeleton_of(name), name.clone()))
            .collect();
        if let Some(manifest) = &manifest {
            let mut findings = Findings::default();
            let metadata = manifest.metadata(&mut findings);
            let purpose = manifest.purpose(&mut findings);
            record_findings(report, manifest_path.clone(), &findings);
            if !options.dry_run {
                self.catalog
                    .describe_collection(&options.project, &batch.collection, &purpose, &metadata)?;
            }
        }
        for (path, image) in image_names(&batch.directory) {
            let (relative_path, name) = match image {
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
            let key = skeleton_of(name.as_str());
            if options.dry_run
                && let Some(other) = keys.get(&key)
            {
                let refusal = BankError::Confusable {
                    project: options.project.clone(),
                    collection: batch.collection.clone(),
                    name,
                    other: other.clone(),
                };
                report.failures.push(ImportFailure {
                    path,
                    reason: refusal.to_string(),
                });
                continue;
            }
            let mut findings = Findings::default();
            let generation = manifest
                .as_ref()
                .and_then(|manifest| manifest.generation(&relative_path, &options.generator, &mut findings));
            record_findings(report, path.clone(), &findings);
            let linked = generation.is_some();
            let entry = NewEntry {
                project: options.project.clone(),
                collection: batch.collection.clone(),
                name,
                origin: Origin::Imported,
                source_path: Some(relative_to(&path, base).display().to_string()),
                generation,
                annotation: AnnotationChange::default(),
            };
            let outcome = if options.dry_run {
                Self::check_image_file(&path)
            } else {
                Self::read_image_file(&path)
                    .and_then(|bytes| self.add(&bytes, &entry, actor))
                    .map(drop)
            };
            match outcome {
                Ok(()) => {
                    existing.insert(entry.name.as_str().to_owned());
                    keys.entry(key).or_insert_with(|| entry.name.as_str().to_owned());
                    report.added = report.added.saturating_add(1);
                    report.linked = report.linked.saturating_add(u64::from(linked));
                }
                Err(error @ (BankError::Image(_) | BankError::Confusable { .. })) => {
                    report.failures.push(ImportFailure {
                        path,
                        reason: error.to_string(),
                    });
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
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

fn relative_to(path: &Path, base: &Path) -> PathBuf {
    path.strip_prefix(base).map_or_else(
        |_| path.file_name().map(PathBuf::from).unwrap_or_default(),
        Path::to_path_buf,
    )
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

fn stem_of(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    without_extension(file_name)
}
