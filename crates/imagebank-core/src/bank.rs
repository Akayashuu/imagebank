use std::env;
use std::fs::{self, DirBuilder, TryLockError};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::annotation::{Annotation, AnnotationChange};
use crate::blob::{BlobStore, GcReport};
use crate::catalog::Catalog;
use crate::entry::{Entry, EntryId, NewEntry};
use crate::error::{BankError, FileAction, InvalidInput, Missing};
use crate::file::read_regular_file;
use crate::image::{ImageFormat, ImageHash, ImageInfo, MAX_IMAGE_BYTES};
use crate::import::ScrubbedGeneration;
use crate::import::secrets::Redaction;
use crate::listing::{
    CollectionSummary, JournalRow, MAX_FILTER_VALUES, MAX_PAGE, ProjectSummary, SearchPage, SearchQuery,
};
use crate::name::{Actor, Slug};
use crate::private_file::open_private;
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
const BLOB_DIR: &str = "blobs";
pub(crate) const PRIVATE_DIR_MODE: u32 = 0o700;
const GC_LOCK_FILE: &str = "gc.lock";
const GARBAGE_MIN_AGE: Duration = Duration::from_secs(3600);
/// The longest an add waits for a running `gc`, kept under the HTTP request timeout.
pub const SHARED_LOCK_WAIT: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(20);

/// The image bank: every use case, whichever door it comes through.
///
/// Holds no open connection; each call opens the index, so a `Bank` is
/// cheap to clone and safe to share between threads and processes.
#[derive(Debug, Clone)]
pub struct Bank {
    root: PathBuf,
    pub(crate) catalog: Catalog,
    pub(crate) blobs: BlobStore,
}

fn open_lock_file(root: &Path) -> Result<fs::File, BankError> {
    let path = root.join(GC_LOCK_FILE);
    open_private(&path).map_err(BankError::io(FileAction::Lock, path))
}

fn lock_shared_within(root: &Path, wait: Duration) -> Result<fs::File, BankError> {
    let file = open_lock_file(root)?;
    let started = Instant::now();
    loop {
        match file.try_lock_shared() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if started.elapsed() < wait => thread::sleep(LOCK_POLL),
            Err(TryLockError::WouldBlock) => return Err(BankError::Held { waited: wait }),
            Err(TryLockError::Error(source)) => {
                return Err(BankError::Io {
                    action: FileAction::Lock,
                    path: root.join(GC_LOCK_FILE).into(),
                    source,
                });
            }
        }
    }
}

fn lock_exclusive(root: &Path) -> Result<fs::File, BankError> {
    let file = open_lock_file(root)?;
    file.lock()
        .map_err(BankError::io(FileAction::Lock, root.join(GC_LOCK_FILE)))?;
    Ok(file)
}

pub(crate) struct ScrubbedEntry(NewEntry);

impl ScrubbedEntry {
    pub(crate) fn with_generation(entry: NewEntry, generation: Option<ScrubbedGeneration>) -> Self {
        Self(NewEntry {
            generation: generation.map(ScrubbedGeneration::into_generation),
            ..entry
        })
    }

    pub(crate) const fn entry(&self) -> &NewEntry {
        &self.0
    }
}

pub(crate) struct StagedImage {
    pub(crate) path: PathBuf,
    pub(crate) entry: ScrubbedEntry,
    pub(crate) image: ImageInfo,
    pub(crate) bytes: Vec<u8>,
}

impl Bank {
    /// Opens the bank in `root`, creating the directory and the index on first use.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when the directory cannot be created and
    /// [`BankError::Database`] when the index cannot be opened, or [`BankError::Migration`] when a migration fails.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, BankError> {
        let root = root.into();
        let blob_root = root.join(BLOB_DIR);
        DirBuilder::new()
            .recursive(true)
            .mode(PRIVATE_DIR_MODE)
            .create(&blob_root)
            .map_err(BankError::io(FileAction::CreateDir, &blob_root))?;
        open_lock_file(&root)?;
        Ok(Self {
            catalog: Catalog::open(&root.join(INDEX_FILE))?,
            blobs: BlobStore::new(blob_root),
            root,
        })
    }

    /// The data directory used when none is given: `$XDG_DATA_HOME/imagebank`, else `~/.local/share/imagebank`.
    pub fn default_root() -> Option<PathBuf> {
        let from_xdg = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        let from_home = || env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"));
        from_xdg.or_else(from_home).map(|base| base.join("imagebank"))
    }

    /// The data directory of this bank.
    pub fn root(&self) -> &Path {
        &self.root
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
        let writing = lock_shared_within(&self.root, SHARED_LOCK_WAIT)?;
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
        let writing = lock_shared_within(&self.root, SHARED_LOCK_WAIT)?;
        let items: Vec<(&NewEntry, &ImageInfo)> = chunk
            .iter()
            .map(|staged| (staged.entry.entry(), &staged.image))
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
        let Ok(_sweeping) = lock_exclusive(&self.root) else {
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
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when the file cannot be read and
    /// [`BankError::Image`] when it is too large.
    pub fn read_image_file(path: &Path) -> Result<Vec<u8>, BankError> {
        read_regular_file(path, u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX))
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

    pub(crate) fn collection_entries(
        &self,
        project: &Slug,
        collection: &Slug,
    ) -> Result<Vec<Entry>, BankError> {
        self.catalog.collection_entries(project, collection)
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
    /// Returns [`BankError::NotFound`] when no image has that hash.
    pub fn image(&self, hash: &ImageHash) -> Result<(ImageFormat, Vec<u8>), BankError> {
        let (format, path) = self.image_file(hash)?;
        Ok((
            format,
            fs::read(&path).map_err(BankError::io(FileAction::Read, path))?,
        ))
    }

    /// The format and the file of an image, for callers that stream it.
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
    /// # Errors
    ///
    /// Returns [`BankError::NotFound`] when no image has that hash, and
    /// [`BankError::Io`] when the file cannot be opened or is larger than
    /// [`MAX_IMAGE_BYTES`].
    pub fn open_image(&self, hash: &ImageHash) -> Result<(ImageFormat, fs::File), BankError> {
        let (format, path) = self.image_file(hash)?;
        let file = fs::File::open(&path).map_err(BankError::io(FileAction::Read, path.clone()))?;
        let length = file
            .metadata()
            .map_err(BankError::io(FileAction::Read, path.clone()))?
            .len();
        if length > u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX) {
            return Err(BankError::io(FileAction::Read, path)(io::Error::new(
                io::ErrorKind::InvalidData,
                "the stored image is larger than the bank's limit",
            )));
        }
        Ok((format, file))
    }

    /// Removes blobs no image refers to and temporary files left by interrupted writes.
    ///
    /// Only files older than an hour go, so a write in progress in another
    /// process keeps its blob.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Io`] when a file cannot be listed or removed.
    pub fn collect_garbage(&self) -> Result<GcReport, BankError> {
        let _sweeping = lock_exclusive(&self.root)?;
        let referenced = self.catalog.image_hashes()?;
        self.blobs.collect_garbage(&referenced, GARBAGE_MIN_AGE)
    }
}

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
