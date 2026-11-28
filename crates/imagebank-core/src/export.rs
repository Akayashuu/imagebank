use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Serialize, Serializer};

use crate::annotation::Annotation;
use crate::bank::Bank;
use crate::catalog::Catalog;
use crate::confusables::collision_key;
use crate::entry::{Entry, Generation};
use crate::error::{BankError, FileAction, IndexAction, InvalidInput, Missing};
use crate::error_path::ErrorPath;
use crate::image::ImageInfo;
use crate::name::Slug;

mod manifest;
mod staging;

use manifest::{ManifestWriter, to_json_line};
use staging::Staging;

const SOURCES_DIR: &str = "sources";
const MANIFEST_FILE: &str = "manifest.json";
const FILE_NAME_MAX_BYTES: usize = 255;
#[cfg(test)]
const EXPORT_PAGE_ENTRIES: usize = 500;

/// What an export wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportReport {
    /// The directory written; a document shows only the last component of an absolute one.
    #[serde(serialize_with = "serialize_client_view")]
    pub directory: PathBuf,
    /// Images copied under `sources/`.
    pub images: u64,
}

fn serialize_client_view<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&ErrorPath::client_view_of(path).display())
}

#[derive(Serialize)]
struct ExportedEntry<'bank> {
    name: &'bank str,
    source: &'bank str,
    image: &'bank ImageInfo,
    generation: Option<&'bank Generation>,
    annotation: &'bank Annotation,
}

impl Bank {
    /// Writes a collection as `manifest.json` plus its images under `sources/`.
    ///
    /// Entry names holding `:` (frames imported from sub-folders) become
    /// sub-folders again, and a file name that would collide with another or
    /// exceed 255 bytes gets a counter or is shortened. The files are first
    /// written to a staging folder beside `target`, created and written through
    /// a held descriptor, and renamed to `target` only once complete, so a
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
        let target_name = folder_name(target)?;
        let (staging, images) = self.catalog.snapshot(IndexAction::Read, |connection| {
            let summary = Catalog::collections_in(connection, project)?
                .into_iter()
                .find(|summary| summary.name == *collection)
                .ok_or_else(|| {
                    BankError::NotFound(Missing::Collection {
                        project: project.clone(),
                        collection: collection.clone(),
                    })
                })?;
            ensure_empty(target)?;
            let staging = Staging::create(parent_of(target))?;
            #[cfg(test)]
            if let Some(hook) = self.after_staging_created {
                hook(staging.path());
            }
            let mut manifest =
                ManifestWriter::begin(&staging, project, collection, &summary.purpose, &summary.metadata)?;
            let mut plan = SourcePlan::default();
            let mut rows = 0_usize;
            Catalog::for_each_collection_entry(connection, project, collection, |entry| {
                rows = rows.saturating_add(1);
                #[cfg(test)]
                if let Some(hook) = self.before_export_row {
                    hook(rows);
                }
                let source = plan.place(&entry);
                let bytes = self.blobs.read(&entry.image.hash, entry.image.format)?;
                let line = to_json_line(&ExportedEntry {
                    name: entry.name.as_str(),
                    source: &source,
                    image: &entry.image,
                    generation: entry.generation.as_ref(),
                    annotation: &entry.annotation,
                })?;
                staging.reserve(bytes.len().saturating_add(line.len()))?;
                staging.write_new(&source, &bytes)?;
                #[cfg(test)]
                if let Some(hook) = self.after_export_write {
                    hook();
                }
                manifest.entry(&line)?;
                #[cfg(test)]
                if let Some(hook) = self
                    .between_export_pages
                    .filter(|_| rows.is_multiple_of(EXPORT_PAGE_ENTRIES))
                {
                    hook(self);
                }
                Ok(())
            })?;
            manifest.finish()?;
            Ok((staging, rows))
        })?;
        staging.clear_empty_target(target, target_name)?;
        #[cfg(test)]
        if let Some(hook) = self.before_publish {
            hook(target);
        }
        staging.publish(target, target_name)?;
        Ok(ExportReport {
            directory: target.to_owned(),
            images: u64::try_from(images).unwrap_or(u64::MAX),
        })
    }
}

fn folder_name(target: &Path) -> Result<&OsStr, BankError> {
    let text = target.to_string_lossy();
    let last = text.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    target
        .file_name()
        .filter(|_| !matches!(last, "" | "." | ".."))
        .ok_or_else(|| {
            InvalidInput::ExportTargetUnnamed {
                path: ErrorPath::as_typed(target.to_owned()),
            }
            .into()
        })
}

fn parent_of(target: &Path) -> &Path {
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn ensure_empty(target: &Path) -> Result<(), BankError> {
    if !target.exists() {
        return Ok(());
    }
    let mut listing = fs::read_dir(target).map_err(BankError::io(FileAction::List, target))?;
    if listing.next().is_some() {
        return Err(InvalidInput::ExportTarget {
            path: target.to_owned().into(),
        }
        .into());
    }
    Ok(())
}

#[derive(Default)]
struct SourcePlan {
    files: HashSet<String>,
    dirs: HashSet<String>,
    next_counters: HashMap<String, u64>,
    #[cfg(test)]
    probes: u64,
}

impl SourcePlan {
    fn place(&mut self, entry: &Entry) -> String {
        self.place_name(entry.name.as_str(), entry.image.format.extension())
    }

    fn place_name(&mut self, name: &str, extension: &str) -> String {
        let mut parts: Vec<&str> = name.split(':').map(sanitize_part).collect();
        let stem = parts.pop().unwrap_or_default();
        let mut folders = String::new();
        for folder in &parts {
            folders.push_str(truncate_bytes(folder, FILE_NAME_MAX_BYTES));
            folders.push('/');
        }
        let counter_key = collision_key(&format!("{folders}{}", file_name(stem, 1, extension)));
        let mut counter = self.next_counters.get(&counter_key).copied().unwrap_or(1);
        loop {
            #[cfg(test)]
            self.count_probe();
            let candidate = format!("{SOURCES_DIR}/{folders}{}", file_name(stem, counter, extension));
            counter = counter.saturating_add(1);
            if self.is_free(&candidate) {
                self.claim(&candidate);
                self.next_counters.insert(counter_key, counter);
                return candidate;
            }
        }
    }

    #[cfg(test)]
    fn count_probe(&mut self) {
        self.probes = self.probes.saturating_add(1);
    }

    fn is_free(&self, candidate: &str) -> bool {
        let key = collision_key(candidate);
        !self.files.contains(&key)
            && !self.dirs.contains(&key)
            && ancestors(&key).all(|dir| !self.files.contains(dir))
    }

    fn claim(&mut self, candidate: &str) {
        let key = collision_key(candidate);
        for dir in ancestors(&key) {
            self.dirs.insert(dir.to_owned());
        }
        self.files.insert(key);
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
    use super::SourcePlan;
    use super::staging::Staging;
    use std::ffi::OsStr;
    use std::fs;

    #[test]
    fn names_differing_only_by_case_get_distinct_sources() {
        let mut plan = SourcePlan::default();
        assert_eq!(plan.place_name("Octopus", "png"), "sources/Octopus.png");
        assert_eq!(plan.place_name("octopus", "png"), "sources/octopus_2.png");
    }

    #[test]
    fn names_differing_only_by_unicode_normalization_get_distinct_sources() {
        let mut plan = SourcePlan::default();
        assert_eq!(plan.place_name("caf\u{e9}", "png"), "sources/caf\u{e9}.png");
        assert_eq!(plan.place_name("cafe\u{301}", "png"), "sources/cafe\u{301}_2.png");
    }

    #[test]
    fn names_colliding_after_truncation_cost_a_bounded_number_of_tries_each() {
        let mut plan = SourcePlan::default();
        let names = 300_u64;
        let stem = "\u{6f22}".repeat(90);
        for number in 0..names {
            plan.place_name(&format!("{stem}{number}"), "png");
        }
        assert!(
            plan.probes <= names * 2,
            "{} tries for {names} names",
            plan.probes
        );
    }

    #[test]
    fn names_colliding_after_truncation_keep_distinct_counters() {
        let mut plan = SourcePlan::default();
        let stem = "\u{6f22}".repeat(90);
        let first = plan.place_name(&format!("{stem}1"), "png");
        let second = plan.place_name(&format!("{stem}2"), "png");
        let third = plan.place_name(&format!("{stem}3"), "png");
        assert!(first.ends_with("\u{6f22}.png"));
        assert!(second.ends_with("_2.png"));
        assert!(third.ends_with("_3.png"));
    }

    #[test]
    fn a_counter_resumes_past_a_name_taken_by_another_stem() {
        let mut plan = SourcePlan::default();
        assert_eq!(plan.place_name("a_2", "png"), "sources/a_2.png");
        assert_eq!(plan.place_name("a", "png"), "sources/a.png");
        assert_eq!(plan.place_name("a", "png"), "sources/a_3.png");
        assert_eq!(plan.place_name("a", "png"), "sources/a_4.png");
    }

    #[test]
    fn publish_never_replaces_a_target_that_appeared_meanwhile() {
        let parent = tempfile::tempdir().unwrap();
        let staging = Staging::create(parent.path()).unwrap();
        staging.write_new("manifest.json", b"exported").unwrap();
        let target = parent.path().join("out");
        fs::create_dir(&target).unwrap();
        assert!(staging.publish(&target, OsStr::new("out")).is_err());
        assert!(target.is_dir());
        assert!(!target.join("manifest.json").exists());
    }
}
