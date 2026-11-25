use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::annotation::Annotation;
use crate::bank::Bank;
use crate::entry::{Entry, Generation};
use crate::error::{BankError, FileAction, InvalidInput, Missing};
use crate::image::ImageInfo;
use crate::listing::{MAX_PAGE, SearchQuery};
use crate::name::Slug;

const SOURCES_DIR: &str = "sources";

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
    /// sub-folders again.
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
        let mut exported = Vec::with_capacity(entries.len());
        for entry in &entries {
            let source = source_path(entry);
            let destination = target.join(&source);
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
        let manifest_path = target.join("manifest.json");
        let text = serde_json::to_string_pretty(&manifest).map_err(BankError::corrupt)?;
        fs::write(&manifest_path, text).map_err(BankError::io(FileAction::Write, &manifest_path))?;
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

fn ensure_empty(target: &Path) -> Result<(), BankError> {
    if !target.exists() {
        return fs::create_dir_all(target).map_err(BankError::io(FileAction::CreateDir, target));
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

fn source_path(entry: &Entry) -> String {
    let parts: Vec<&str> = entry
        .name
        .as_str()
        .split(':')
        .map(|part| match part {
            "" | "." | ".." => "_",
            other => other,
        })
        .collect();
    format!(
        "{SOURCES_DIR}/{}.{}",
        parts.join("/"),
        entry.image.format.extension()
    )
}
