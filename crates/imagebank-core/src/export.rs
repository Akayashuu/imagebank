use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::Serialize;
use serde_json::{Map, Value};
use tempfile::TempDir;

use crate::annotation::Annotation;
use crate::bank::{Bank, PRIVATE_DIR_MODE};
use crate::entry::{Entry, Generation};
use crate::error::{BankError, FileAction, InvalidInput, Missing};
use crate::image::ImageInfo;
use crate::listing::{MAX_PAGE, SearchQuery};
use crate::name::Slug;

const SOURCES_DIR: &str = "sources";
const MANIFEST_FILE: &str = "manifest.json";
const STAGING_PREFIX: &str = ".imagebank-export-";
const FILE_NAME_MAX_BYTES: usize = 255;

/// What an export wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportReport {
    /// The directory written.
    pub directory: PathBuf,
    /// Images copied under `sources/`.
    pub images: u64,
}

#[derive(Serialize)]
struct ExportManifest<'bank> {
    project: &'bank Slug,
    collection: &'bank Slug,
    purpose: &'bank str,
    metadata: &'bank Map<String, Value>,
    exported_at: Timestamp,
    entries: Vec<ExportedEntry<'bank>>,
}

#[derive(Serialize)]
struct ExportedEntry<'bank> {
    name: &'bank str,
    source: String,
    image: &'bank ImageInfo,
    generation: Option<&'bank Generation>,
    annotation: &'bank Annotation,
}

impl Bank {
    /// Writes a collection as `manifest.json` plus its images under `sources/`.
    ///
    /// Entry names holding `:` (frames imported from sub-folders) become
    /// sub-folders again, and a file name that would collide with another or
    /// exceed 255 bytes gets a counter or is shortened. The files are first written to a staging folder
    /// beside `target`, which is renamed to `target` only once complete, so a
    /// failed export leaves no partial folder behind. The published folder is
    /// readable by its owner only.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when the collection does not exist,
    /// [`BankError::Input`] when the target directory is not empty, and
    /// [`BankError::Io`] when a file cannot be written.
    pub fn export(
        &self,
        project: &Slug,
        collection: &Slug,
        target: &Path,
    ) -> Result<ExportReport, BankError> {
        ensure_names_a_folder(target)?;
        let summary = self
            .collections(project)?
            .into_iter()
            .find(|summary| summary.name == *collection)
            .ok_or_else(|| {
                BankError::NotFound(Missing::Collection {
                    project: project.clone(),
                    collection: collection.clone(),
                })
            })?;
        ensure_empty(target)?;
        let mut entries = self.all_entries(project, collection)?;
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        let mut plan = SourcePlan::default();
        let sources: Vec<String> = entries.iter().map(|entry| plan.place(entry)).collect();
        let staging = staging_dir(target)?;
        let mut exported = Vec::with_capacity(entries.len());
        for (entry, source) in entries.iter().zip(sources) {
            let destination = staging.path().join(&source);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(BankError::io(FileAction::CreateDir, parent))?;
            }
            let bytes = self.blobs.read(&entry.image.hash, entry.image.format)?;
            fs::write(&destination, bytes).map_err(BankError::io(FileAction::Write, &destination))?;
            exported.push(ExportedEntry {
                name: entry.name.as_str(),
                source,
                image: &entry.image,
                generation: entry.generation.as_ref(),
                annotation: &entry.annotation,
            });
        }
        let manifest = ExportManifest {
            project,
            collection,
            purpose: &summary.purpose,
            metadata: &summary.metadata,
            exported_at: Timestamp::now(),
            entries: exported,
        };
        let manifest_path = staging.path().join(MANIFEST_FILE);
        let text = serde_json::to_string_pretty(&manifest).map_err(BankError::corrupt)?;
        fs::write(&manifest_path, text).map_err(BankError::io(FileAction::Write, &manifest_path))?;
        clear_empty_target(target)?;
        publish(&staging, target)?;
        Ok(ExportReport {
            directory: target.to_owned(),
            images: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        })
    }

    fn all_entries(&self, project: &Slug, collection: &Slug) -> Result<Vec<Entry>, BankError> {
        let mut query = SearchQuery {
            project: Some(project.clone()),
            collection: Some(collection.clone()),
            limit: MAX_PAGE,
            ..SearchQuery::default()
        };
        let mut entries = Vec::new();
        loop {
            let page = self.search(&query)?;
            let fetched = u32::try_from(page.entries.len()).unwrap_or(u32::MAX);
            entries.extend(page.entries);
            if fetched < MAX_PAGE {
                return Ok(entries);
            }
            query.offset = query.offset.saturating_add(fetched);
        }
    }
}

fn ensure_names_a_folder(target: &Path) -> Result<(), BankError> {
    let text = target.to_string_lossy();
    let last = text.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    if matches!(last, "" | "." | "..") {
        return Err(InvalidInput::ExportTargetUnnamed {
            path: target.to_owned(),
        }
        .into());
    }
    Ok(())
}

fn ensure_empty(target: &Path) -> Result<(), BankError> {
    if !target.exists() {
        return Ok(());
    }
    let mut listing = fs::read_dir(target).map_err(BankError::io(FileAction::List, target))?;
    if listing.next().is_some() {
        return Err(InvalidInput::ExportTarget {
            path: target.to_owned(),
        }
        .into());
    }
    Ok(())
}

fn staging_dir(target: &Path) -> Result<TempDir, BankError> {
    let parent = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent).map_err(BankError::io(FileAction::CreateDir, parent))?;
    tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .permissions(fs::Permissions::from_mode(PRIVATE_DIR_MODE))
        .tempdir_in(parent)
        .map_err(BankError::io(FileAction::CreateDir, parent))
}

fn publish(staging: &TempDir, target: &Path) -> Result<(), BankError> {
    renameat_with(CWD, staging.path(), CWD, target, RenameFlags::NOREPLACE)
        .map_err(io::Error::from)
        .map_err(BankError::io(FileAction::Write, target))
}

fn clear_empty_target(target: &Path) -> Result<(), BankError> {
    if target.exists() {
        fs::remove_dir(target).map_err(BankError::io(FileAction::Write, target))?;
    }
    Ok(())
}

#[derive(Default)]
struct SourcePlan {
    files: HashSet<String>,
    dirs: HashSet<String>,
}

impl SourcePlan {
    fn place(&mut self, entry: &Entry) -> String {
        let mut parts: Vec<&str> = entry.name.as_str().split(':').map(sanitize_part).collect();
        let stem = parts.pop().unwrap_or_default();
        let mut folders = String::new();
        for folder in &parts {
            folders.push_str(truncate_bytes(folder, FILE_NAME_MAX_BYTES));
            folders.push('/');
        }
        let extension = entry.image.format.extension();
        let mut counter: u64 = 1;
        loop {
            let candidate = format!("{SOURCES_DIR}/{folders}{}", file_name(stem, counter, extension));
            if self.is_free(&candidate) {
                self.claim(&candidate);
                return candidate;
            }
            counter = counter.saturating_add(1);
        }
    }

    fn is_free(&self, candidate: &str) -> bool {
        !self.files.contains(candidate)
            && !self.dirs.contains(candidate)
            && ancestors(candidate).all(|dir| !self.files.contains(dir))
    }

    fn claim(&mut self, candidate: &str) {
        self.files.insert(candidate.to_owned());
        for dir in ancestors(candidate) {
            self.dirs.insert(dir.to_owned());
        }
    }
}

fn sanitize_part(part: &str) -> &str {
    match part {
        "" | "." | ".." => "_",
        other => other,
    }
}

fn file_name(stem: &str, counter: u64, extension: &str) -> String {
    let suffix = if counter == 1 {
        String::new()
    } else {
        format!("_{counter}")
    };
    let room = FILE_NAME_MAX_BYTES
        .saturating_sub(extension.len())
        .saturating_sub(1)
        .saturating_sub(suffix.len());
    format!("{}{suffix}.{extension}", truncate_bytes(stem, room))
}

fn truncate_bytes(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default()
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/')
        .map(|(index, _)| path.get(..index).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::publish;
    use std::fs;

    #[test]
    fn publish_never_replaces_a_target_that_appeared_meanwhile() {
        let parent = tempfile::tempdir().unwrap();
        let staging = tempfile::Builder::new()
            .prefix(".staging")
            .tempdir_in(parent.path())
            .unwrap();
        fs::write(staging.path().join("manifest.json"), "exported").unwrap();
        let target = parent.path().join("out");
        fs::create_dir(&target).unwrap();
        assert!(publish(&staging, &target).is_err());
        assert!(target.is_dir());
        assert!(!target.join("manifest.json").exists());
    }
}
