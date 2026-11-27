use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use crate::annotation::{Annotation, AnnotationChange};
use crate::blob::{BlobStore, Garbage, GcReport};
use crate::catalog::Catalog;
use crate::entry::{Entry, EntryId, NewEntry};
use crate::error::{BankError, InvalidInput, Missing};
use crate::file::read_regular_file;
use crate::image::{ImageFormat, ImageHash, ImageInfo, MAX_IMAGE_BYTES};
use crate::import::secrets::Redaction;
use crate::listing::{
    CollectionSummary, JournalRow, MAX_FILTER_VALUES, MAX_PAGE, ProjectSummary, SearchPage, SearchQuery,
};
use crate::lock::{LockAnchor, hand_over, lock_exclusive_within, lock_shared_within, lock_sweep_within};
use crate::name::{Actor, Slug};
use crate::root::PinnedDir;
use crate::text::{MAX_SEARCH_TEXT_BYTES, check_text};

/// An entry as stored, with the secrets its generation lost on the way in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Added {
    /// The entry as stored.
    #[serde(flatten)]
    pub entry: Entry,
    /// Keys dropped and values redacted from the generation, counts only.
    pub redaction: Redaction,
}

#[derive(Debug)]
pub(crate) struct ChunkOutcome {
    pub(crate) outcomes: Vec<Result<Option<Entry>, BankError>>,
    pub(crate) leftovers: Vec<ImageHash>,
}

const INDEX_FILE: &str = "imagebank.db";
pub(crate) const BLOB_DIR: &str = "blobs";
pub(crate) const PRIVATE_DIR_MODE: u32 = 0o700;
const GARBAGE_MIN_AGE: Duration = Duration::from_secs(3600);
const GARBAGE_BATCH_FILES: usize = 256;
/// The longest an add waits for a running `gc`, kept under the HTTP request timeout.
pub const SHARED_LOCK_WAIT: Duration = Duration::from_secs(10);
/// The longest a `gc` or a removal waits for the bank's other writers to finish.
pub const EXCLUSIVE_LOCK_WAIT: Duration = Duration::from_secs(10);
/// The longest a `gc` sweep waits for the writers in flight before it gives up with [`BankError::Held`].
pub const SWEEP_DRAIN_DEADLINE: Duration = Duration::from_secs(120);

/// The image bank: every use case, whichever door it comes through.
///
/// Holds no open connection; each call opens the index, so a `Bank` is
/// cheap to clone and safe to share between threads and processes.
#[derive(Debug, Clone)]
pub struct Bank {
    root: Arc<PinnedDir>,
    blob_dir: Arc<PinnedDir>,
    pub(crate) catalog: Catalog,
    pub(crate) blobs: BlobStore,
    anchor: Arc<LockAnchor>,
    #[cfg(test)]
    between_batches: Option<fn(&Bank)>,
    #[cfg(test)]
    pub(crate) between_export_pages: Option<fn(&Bank)>,
    #[cfg(test)]
    pub(crate) after_staging_created: Option<fn(&Path)>,
    #[cfg(test)]
    pub(crate) before_publish: Option<fn(&Path)>,
    #[cfg(test)]
    pub(crate) before_export_row: Option<fn(usize)>,
    #[cfg(test)]
    pub(crate) after_export_write: Option<fn()>,
}

pub(crate) struct StagedImage {
    pub(crate) path: PathBuf,
    pub(crate) entry: NewEntry,
    pub(crate) image: ImageInfo,
    pub(crate) bytes: Vec<u8>,
}

fn data_base(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |path: PathBuf| path.is_absolute().then_some(path);
    xdg.map(PathBuf::from).and_then(absolute).or_else(|| {
        home.map(PathBuf::from)
            .and_then(absolute)
            .map(|home| home.join(".local").join("share"))
    })
}

fn image_limit() -> u64 {
    u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX)
}

impl Bank {
    /// Opens the bank in `root`, creating the directory and the index on first use.
    ///
    /// The root, its `blobs` folder and the index must each be a plain folder or file:
    /// a symbolic link at any of them is refused with [`BankError::Refused`]
    /// (`Refusal::Link`), as is a path that is not a folder where one is needed or a
    /// folder owned by another user. Each path is checked without following links, so
    /// the bank never reads or writes through one. The bank holds its lock on the root
    /// folder itself, and refuses later if the root path no longer names that folder.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when the directory cannot be created,
    /// [`BankError::Refused`] when a path is a link or not what the bank needs, and
    /// [`BankError::Database`] when the index cannot be opened or migrated.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, BankError> {
        Self::open_checked(&root.into(), |_| {})
    }

    fn open_checked(root: &Path, after_check: impl FnOnce(&Path)) -> Result<Self, BankError> {
        let root = PinnedDir::open_root(root)?;
        after_check(root.display_path());
        let blob_dir = Arc::new(root.open_child(BLOB_DIR)?);
        let anchor = Arc::new(LockAnchor::pin(&root)?);
        Ok(Self {
            catalog: Catalog::open(&root, INDEX_FILE)?,
            blobs: BlobStore::new(Arc::clone(&blob_dir)),
            anchor,
            #[cfg(test)]
            between_batches: None,
            #[cfg(test)]
            between_export_pages: None,
            #[cfg(test)]
            after_staging_created: None,
            #[cfg(test)]
            before_publish: None,
            #[cfg(test)]
            before_export_row: None,
            #[cfg(test)]
            after_export_write: None,
            root: Arc::new(root),
            blob_dir,
        })
    }

    /// The data directory used when none is given: `$XDG_DATA_HOME/imagebank`, else `~/.local/share/imagebank`.
    pub fn default_root() -> Option<PathBuf> {
        data_base(env::var_os("XDG_DATA_HOME"), env::var_os("HOME")).map(|base| base.join("imagebank"))
    }

    /// The data directory of this bank.
    pub fn root(&self) -> &Path {
        self.root.display_path()
    }

    /// Stores an image and places it in a collection.
    ///
    /// Waits at most [`SHARED_LOCK_WAIT`] for a running collection.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Image`] when the bytes are not a stored format,
    /// [`BankError::Held`] when a collection holds the bank past the wait,
    /// [`BankError::Conflict`] when the name is taken in that collection,
    /// [`BankError::Confusable`] when another name there reads the same, and
    /// [`BankError::Io`] or [`BankError::Database`] when storage fails.
    ///
    /// Secrets in the generation are dropped or redacted first, as [`Bank::add_reporting`] reports.
    pub fn add(&self, bytes: impl AsRef<[u8]>, entry: &NewEntry, actor: &Actor) -> Result<Entry, BankError> {
        self.add_reporting(bytes, entry, actor).map(|added| added.entry)
    }

    /// Stores an image like [`Bank::add`] and reports what was dropped or redacted from its generation.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Image`] when the bytes are not a stored format,
    /// [`BankError::Held`] when a collection holds the bank past the wait,
    /// [`BankError::Conflict`] when the name is taken in that collection,
    /// [`BankError::Confusable`] when another name there reads the same, and
    /// [`BankError::Io`] or [`BankError::Database`] when storage fails.
    pub fn add_reporting(
        &self,
        bytes: impl AsRef<[u8]>,
        entry: &NewEntry,
        actor: &Actor,
    ) -> Result<Added, BankError> {
        let bytes = bytes.as_ref();
        let image = ImageInfo::read(bytes)?;
        let (entry, redaction) = entry.scrubbed();
        entry.check_text_limits()?;
        entry.annotation.check_limits()?;
        let writing = lock_shared_within(&self.anchor, SHARED_LOCK_WAIT)?;
        self.catalog.check_name_free(&entry)?;
        let mut written = Vec::new();
        let outcome = self
            .blobs
            .put_all([(&image, bytes)], &mut written)
            .and_then(|()| self.catalog.add_entry(&entry, &image, actor));
        drop(writing);
        match outcome {
            Ok(added) => Ok(Added {
                entry: added,
                redaction,
            }),
            Err(error) => {
                self.remove_unreferenced(&written);
                Err(error)
            }
        }
    }

    pub(crate) fn add_chunk(&self, chunk: &[StagedImage], actor: &Actor) -> Result<ChunkOutcome, BankError> {
        let writing = lock_shared_within(&self.anchor, SHARED_LOCK_WAIT)?;
        let items: Vec<(&NewEntry, &ImageInfo)> = chunk
            .iter()
            .map(|staged| (&staged.entry, &staged.image))
            .collect();
        let mut written = Vec::new();
        let outcomes = self
            .blobs
            .put_all(
                chunk
                    .iter()
                    .map(|staged| (&staged.image, staged.bytes.as_slice())),
                &mut written,
            )
            .and_then(|()| self.catalog.add_entries(&items, actor));
        drop(writing);
        match outcomes {
            Ok(outcomes) => {
                let leftovers = if outcomes.iter().any(|outcome| !matches!(outcome, Ok(Some(_)))) {
                    self.remove_unreferenced(&written)
                } else {
                    Vec::new()
                };
                Ok(ChunkOutcome { outcomes, leftovers })
            }
            Err(error) => {
                self.remove_unreferenced(&written);
                Err(error)
            }
        }
    }

    fn remove_unreferenced(&self, written: &[ImageInfo]) -> Vec<ImageHash> {
        if written.is_empty() {
            return Vec::new();
        }
        let Ok(_sweeping) = lock_exclusive_within(&self.anchor, EXCLUSIVE_LOCK_WAIT) else {
            return written.iter().map(|info| info.hash.clone()).collect();
        };
        written
            .iter()
            .filter(|info| match self.catalog.image_stored(&info.hash) {
                Ok(stored) => !stored && self.blobs.remove(info).is_err(),
                Err(_) => true,
            })
            .map(|info| info.hash.clone())
            .collect()
    }

    /// Reads an image file from disk, refusing anything over the size limit before reading it.
    ///
    /// Only the last path component is refused when it is a symbolic link. Folders above it
    /// are followed; an import walks its tree from a root and checks every folder on the way.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when the file cannot be read and
    /// [`BankError::Image`] when it is too large.
    pub fn read_image_file(path: &Path) -> Result<Vec<u8>, BankError> {
        read_regular_file(path, image_limit())
    }

    /// Checks that an image file would be accepted, without storing anything.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when the file cannot be read and
    /// [`BankError::Image`] when its bytes are not an accepted image.
    pub fn check_image_file(path: &Path) -> Result<(), BankError> {
        let bytes = Self::read_image_file(path)?;
        ImageInfo::read(&bytes)?;
        Ok(())
    }

    /// One entry in full.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no entry has that id.
    pub fn get(&self, id: EntryId) -> Result<Entry, BankError> {
        self.catalog.entry(id)
    }

    /// Finds entries, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Input`] when the page size is out of range, when
    /// more than [`MAX_FILTER_VALUES`] statuses or tags are given, or when a
    /// collection is given without its project, and [`BankError::NotFound`]
    /// when the project, or the collection in it, does not exist.
    pub fn search(&self, query: &SearchQuery) -> Result<SearchPage, BankError> {
        if query.limit == 0 || query.limit > MAX_PAGE {
            return Err(InvalidInput::Limit {
                limit: query.limit,
                max: MAX_PAGE,
            }
            .into());
        }
        check_filter_counts(query)?;
        if let Some(text) = &query.text {
            check_text("search text", text, MAX_SEARCH_TEXT_BYTES)?;
        }
        if query.collection.is_some() && query.project.is_none() {
            return Err(InvalidInput::CollectionWithoutProject.into());
        }
        if let Some(project) = &query.project {
            self.catalog.require_project(project)?;
            if let Some(collection) = &query.collection {
                self.catalog.require_collection(project, collection)?;
            }
        }
        self.catalog.search(query)
    }

    /// Changes the annotation of an entry and journals every field that moved.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Input`] when the change moves more tags or a longer note than the bank
    /// accepts, and [`BankError::NotFound`] when no entry has that id.
    pub fn annotate(
        &self,
        id: EntryId,
        change: &AnnotationChange,
        actor: &Actor,
    ) -> Result<Annotation, BankError> {
        self.catalog.annotate(id, change, actor)
    }

    /// The journal of an entry, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no entry has that id.
    pub fn history(&self, id: EntryId) -> Result<Vec<JournalRow>, BankError> {
        self.catalog.history(id)
    }

    /// Every project with its counts.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Database`] when the index cannot be read.
    pub fn projects(&self) -> Result<Vec<ProjectSummary>, BankError> {
        self.catalog.projects()
    }

    /// The collections of a project, newest name first.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when the project does not exist.
    pub fn collections(&self, project: &Slug) -> Result<Vec<CollectionSummary>, BankError> {
        self.catalog.collections(project)
    }

    /// Creates a project, or finds it when it exists; the flag tells whether it was created.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Database`] when the index cannot be written.
    pub fn create_project(
        &self,
        project: &Slug,
        description: &str,
    ) -> Result<(ProjectSummary, bool), BankError> {
        let created = self.catalog.create_project(project, description)?;
        let summary = self
            .projects()?
            .into_iter()
            .find(|summary| summary.name == *project)
            .ok_or_else(|| BankError::NotFound(Missing::Project(project.clone())))?;
        Ok((summary, created))
    }

    /// The bytes of an image and their format.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no image has that hash, and
    /// [`BankError::Integrity`] when the stored file does not hash to its name.
    pub fn image(&self, hash: &ImageHash) -> Result<(ImageFormat, Vec<u8>), BankError> {
        let format = self.catalog.image_format(hash)?;
        Ok((format, self.blobs.read(hash, format)?))
    }

    /// The format of a stored image.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no image has that hash.
    pub fn image_format(&self, hash: &ImageHash) -> Result<ImageFormat, BankError> {
        self.catalog.image_format(hash)
    }

    /// The format and the path of an image's blob, for callers that report the path on failure.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no image has that hash.
    pub fn image_file(&self, hash: &ImageHash) -> Result<(ImageFormat, PathBuf), BankError> {
        let format = self.catalog.image_format(hash)?;
        Ok((format, self.blobs.path(hash, format)))
    }

    /// The format and an open file of an image, for callers that stream it without holding it.
    ///
    /// The file is hashed before it is returned, so a stored file that does not hash to its name is
    /// never streamed. The file is rewound to its start.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no image has that hash,
    /// [`BankError::Refused`] when the stored file is a link, [`BankError::Integrity`]
    /// when it does not hash to its name, and [`BankError::Io`] when the file cannot be
    /// opened or is larger than [`MAX_IMAGE_BYTES`].
    pub fn open_image(&self, hash: &ImageHash) -> Result<(ImageFormat, fs::File), BankError> {
        let format = self.catalog.image_format(hash)?;
        Ok((format, self.blobs.open_verified(hash, format)?))
    }

    /// Removes blobs no image refers to and temporary files left by interrupted writes.
    ///
    /// Only files older than an hour go, so a write in progress in another
    /// process keeps its blob. The folders are walked without the bank's
    /// lock. The removals then take the exclusive lock in batches of 256
    /// files, and each batch releases it before the next one is taken. When a
    /// write is waiting, the sweep leaves the lock free for a short gap before
    /// the next batch, so a waiting write gets in. Every blob is checked
    /// against the index again under the lock, so an add that landed during
    /// the walk keeps its blob. A write waits at most two batches and the gap.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Held`] when a batch cannot get the lock in time,
    /// and [`BankError::Io`] when a file cannot be listed or removed. Removals
    /// made before the error stay made.
    pub fn collect_garbage(&self) -> Result<GcReport, BankError> {
        self.anchor.ensure_current()?;
        let mut walk = self
            .blobs
            .garbage_walk(GARBAGE_MIN_AGE, self.blob_dir.descriptor())?;
        let mut report = GcReport::default();
        loop {
            let batch = walk.next_batch(GARBAGE_BATCH_FILES)?;
            #[cfg(test)]
            if let Some(hook) = self.between_batches {
                hook(self);
            }
            self.sweep_batch(&batch, &mut report)?;
            if batch.len() < GARBAGE_BATCH_FILES {
                return Ok(report);
            }
            hand_over(&self.anchor)?;
        }
    }

    fn sweep_batch(&self, batch: &[Garbage], report: &mut GcReport) -> Result<(), BankError> {
        let hashes: Vec<Option<ImageHash>> = batch.iter().map(kept_hash).collect();
        let _sweeping = lock_sweep_within(&self.anchor, SWEEP_DRAIN_DEADLINE)?;
        let candidates: Vec<&ImageHash> = hashes.iter().flatten().collect();
        let stored = self.catalog.stored_among(&candidates)?;
        for (garbage, hash) in batch.iter().zip(&hashes) {
            let kept = hash.as_ref().is_some_and(|hash| stored.contains(hash.as_str()));
            if !kept {
                garbage.remove(report)?;
            }
        }
        Ok(())
    }
}

fn kept_hash(garbage: &Garbage) -> Option<ImageHash> {
    if garbage.is_temp() {
        return None;
    }
    garbage.stem().parse().ok()
}

#[cfg(test)]
mod tests;
fn check_filter_counts(query: &SearchQuery) -> Result<(), InvalidInput> {
    for (what, count) in [("statuses", query.statuses.len()), ("tags", query.tags.len())] {
        if count > MAX_FILTER_VALUES {
            return Err(InvalidInput::TooManyFilters {
                what,
                count,
                max: MAX_FILTER_VALUES,
            });
        }
    }
    Ok(())
}
