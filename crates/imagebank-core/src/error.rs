use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::ErrorCode;
use thiserror::Error;

use crate::entry::EntryId;
use crate::image::{ImageHash, InvalidHash, UnsupportedImage};
use crate::name::{EntryName, InvalidName, Slug};

/// Everything a bank operation can fail with.
#[derive(Debug, Error)]
pub enum BankError {
    /// A name breaks its rules.
    #[error(transparent)]
    Name(#[from] InvalidName),
    /// An image hash does not parse.
    #[error(transparent)]
    Hash(#[from] InvalidHash),
    /// The bytes are not an image the bank stores.
    #[error(transparent)]
    Image(#[from] UnsupportedImage),
    /// A value is out of range or malformed.
    #[error(transparent)]
    Input(#[from] InvalidInput),
    /// What the operation names does not exist.
    #[error("{0} does not exist")]
    NotFound(Missing),
    /// The entry name is already taken in that collection.
    #[error("`{name}` already exists in {project}/{collection}")]
    Conflict {
        /// The project of the collection.
        project: Slug,
        /// The collection holding the name.
        collection: Slug,
        /// The taken name.
        name: EntryName,
    },
    /// The name reads like another name in that collection once confusable characters are folded.
    #[error("`{name}` is confusable with `{other}` in {project}/{collection}")]
    Confusable {
        /// The project of the collection.
        project: Slug,
        /// The collection holding the other name.
        collection: Slug,
        /// The refused name.
        name: EntryName,
        /// The stored name it reads like.
        other: String,
    },
    /// Another process held the write lock for longer than the busy timeout.
    #[error("the index is locked by another writer, try again")]
    Busy(#[source] rusqlite::Error),
    /// A collection held the bank for longer than the wait an add allows.
    #[error("the bank stayed held by a collection for {waited:?}, try again")]
    Held {
        /// How long the add waited.
        waited: Duration,
    },
    /// A file could not be read or written.
    #[error("cannot {action} {path}")]
    Io {
        /// What was being done.
        action: FileAction,
        /// The file or directory.
        path: ErrorPath,
        /// What the system reported.
        source: io::Error,
    },
    /// The index refused a statement.
    #[error("the index failed")]
    Database(#[source] rusqlite::Error),
    /// The index holds a value this version cannot read.
    #[error("the index holds an unreadable value: {reason}")]
    Corrupt {
        /// What could not be read.
        reason: String,
    },
}

impl From<rusqlite::Error> for BankError {
    fn from(error: rusqlite::Error) -> Self {
        if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
            || error.sqlite_error_code() == Some(ErrorCode::DatabaseLocked)
        {
            Self::Busy(error)
        } else {
            Self::Database(error)
        }
    }
}

impl BankError {
    pub(crate) fn io(action: FileAction, path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = ErrorPath::from(path.into());
        move |source| Self::Io { action, path, source }
    }

    pub(crate) fn rebased(self, base: &Path, root: &Path) -> Self {
        match self {
            Self::Io { action, path, source } => Self::Io {
                action,
                path: path.rebased(base, root),
                source,
            },
            Self::Input(input) => Self::Input(input.rebased(base, root)),
            other @ (Self::Name(_)
            | Self::Hash(_)
            | Self::Image(_)
            | Self::NotFound(_)
            | Self::Conflict { .. }
            | Self::Confusable { .. }
            | Self::Busy(_)
            | Self::Held { .. }
            | Self::Database(_)
            | Self::Corrupt { .. }) => other,
        }
    }

    pub(crate) fn corrupt(reason: impl fmt::Display) -> Self {
        Self::Corrupt {
            reason: reason.to_string(),
        }
    }
}

/// What a failed file operation was doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    /// Reading a file.
    Read,
    /// Writing a file.
    Write,
    /// Creating a directory.
    CreateDir,
    /// Listing a directory.
    List,
    /// Removing a file.
    Remove,
    /// Opening or locking the bank's lock file.
    Lock,
}

impl fmt::Display for FileAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::CreateDir => "create the directory",
            Self::List => "list",
            Self::Remove => "remove",
            Self::Lock => "lock",
        })
    }
}

/// The thing an operation named that does not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// A project.
    Project(Slug),
    /// A collection of a project.
    Collection {
        /// The project.
        project: Slug,
        /// The collection.
        collection: Slug,
    },
    /// An entry.
    Entry(EntryId),
    /// An image.
    Image(ImageHash),
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(project) => write!(f, "project `{project}`"),
            Self::Collection { project, collection } => write!(f, "collection `{project}/{collection}`"),
            Self::Entry(id) => write!(f, "entry {id}"),
            Self::Image(hash) => write!(f, "image {hash}"),
        }
    }
}

/// A value that parses but breaks a rule of the bank.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidInput {
    /// A rating outside 0 to 5.
    #[error("a rating is 0 to 5, not {rating}")]
    Rating {
        /// The refused rating.
        rating: i64,
    },
    /// A rating that is not a whole number.
    #[error("a rating is 0 to 5, not `{text}`")]
    RatingText {
        /// The refused text, as written.
        text: String,
    },
    /// A status that is not one of the four.
    #[error("`{status}` is not a status: unreviewed, keep, maybe or reject")]
    Status {
        /// The refused status.
        status: String,
    },
    /// A page size outside 1 to the maximum.
    #[error("a page holds 1 to {max} entries, not {limit}")]
    Limit {
        /// The refused size.
        limit: u32,
        /// The largest page.
        max: u32,
    },
    /// More statuses or tags in one search than the bank takes.
    #[error("a search takes at most {max} {what}, not {count}")]
    TooManyFilters {
        /// Which filter, `statuses` or `tags`.
        what: &'static str,
        /// How many were given.
        count: usize,
        /// The most that are taken.
        max: usize,
    },
    /// A collection filter without its project.
    #[error("filtering on a collection needs its project too")]
    CollectionWithoutProject,
    /// Generation options or collection metadata that are not a JSON object.
    #[error("{what} must be a JSON object")]
    NotAnObject {
        /// Which value was refused.
        what: &'static str,
    },
    /// A file name without a usable stem to name the entry after.
    #[error("`{file}` has no usable name, pass one")]
    NoName {
        /// The file.
        file: String,
    },
    /// An export target that already holds files.
    #[error("{path} is not empty, export into a new directory")]
    ExportTarget {
        /// The directory.
        path: ErrorPath,
    },
    /// An export target that names no folder of its own, so it cannot be replaced.
    #[error("{path} names no folder of its own, give the new directory's name")]
    ExportTargetUnnamed {
        /// The target as given.
        path: ErrorPath,
    },
    /// A change that adds and removes more tags than one call may move.
    #[error("a change moves at most {max} tags, not {count}")]
    TooManyTags {
        /// The tags the change adds and removes together.
        count: usize,
        /// The most one change may move.
        max: usize,
    },
    /// A change that would leave an entry with more tags than one entry may hold.
    #[error("an entry holds at most {max} tags, not {count}")]
    TooManyTagsOnEntry {
        /// The tags the entry would hold.
        count: usize,
        /// The most tags an entry may hold.
        max: usize,
    },
    /// A text field longer than the bank stores.
    #[error("{field} holds at most {max} bytes, not {bytes}")]
    TextTooLong {
        /// Which field is too long.
        field: &'static str,
        /// The bytes the field holds.
        bytes: usize,
        /// The most the field may hold.
        max: usize,
    },
    /// Generation options nested deeper than the bank keeps.
    #[error("generation options nest at most {max} levels deep")]
    OptionsTooDeep {
        /// The deepest the options may nest.
        max: usize,
    },
    /// A note longer than the bank stores.
    #[error("a note holds at most {max} bytes, not {bytes}")]
    NoteTooLong {
        /// The bytes the note holds.
        bytes: usize,
        /// The most a note may hold.
        max: usize,
    },
    /// A directory to import that holds no image.
    #[error("{path} holds no image to import")]
    NothingToImport {
        /// The directory.
        path: ErrorPath,
    },
    /// A file to read that is not a regular file, such as a device, a pipe or a folder.
    #[error("{path} is not a regular file")]
    NotARegularFile {
        /// The file as given.
        path: ErrorPath,
    },
    /// A file to read that is larger than the bank reads for its kind.
    #[error("{path} is larger than the {limit} byte limit")]
    FileTooLarge {
        /// The file as given.
        path: ErrorPath,
        /// The largest size read, in bytes.
        limit: u64,
    },
}

impl InvalidInput {
    pub(crate) fn rebased(self, base: &Path, root: &Path) -> Self {
        match self {
            Self::ExportTarget { path } => Self::ExportTarget {
                path: path.rebased(base, root),
            },
            Self::ExportTargetUnnamed { path } => Self::ExportTargetUnnamed {
                path: path.rebased(base, root),
            },
            Self::NothingToImport { path } => Self::NothingToImport {
                path: path.rebased(base, root),
            },
            Self::NotARegularFile { path } => Self::NotARegularFile {
                path: path.rebased(base, root),
            },
            Self::FileTooLarge { path, limit } => Self::FileTooLarge {
                path: path.rebased(base, root),
                limit,
            },
            other @ (Self::Rating { .. }
            | Self::RatingText { .. }
            | Self::Status { .. }
            | Self::Limit { .. }
            | Self::CollectionWithoutProject
            | Self::NotAnObject { .. }
            | Self::NoName { .. }
            | Self::TooManyTags { .. }
            | Self::TooManyTagsOnEntry { .. }
            | Self::NoteTooLong { .. }
            | Self::TooManyFilters { .. }
            | Self::TextTooLong { .. }
            | Self::OptionsTooDeep { .. }) => other,
        }
    }
}

/// A path an error names: the full path for a log, and the path a client may read.
///
/// A new value shows only the file name, so an error that is not rebased
/// cannot name a directory. [`BankError::rebased`] shows the path relative to
/// the root the operation works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorPath {
    full: PathBuf,
    shown: PathBuf,
}

impl ErrorPath {
    pub(crate) fn as_typed(path: PathBuf) -> Self {
        Self {
            shown: path.clone(),
            full: path,
        }
    }

    /// The path as the system knows it, for the server's or a tool's own log.
    #[must_use]
    pub fn full(&self) -> &Path {
        &self.full
    }

    fn rebased(self, base: &Path, root: &Path) -> Self {
        let shown = match self.full.strip_prefix(base) {
            Ok(relative) if relative.as_os_str().is_empty() => root.to_path_buf(),
            Ok(relative) => relative.to_path_buf(),
            Err(_) => self.shown,
        };
        Self {
            full: self.full,
            shown,
        }
    }
}

impl From<PathBuf> for ErrorPath {
    fn from(full: PathBuf) -> Self {
        let shown = full.file_name().map_or_else(|| PathBuf::from("."), PathBuf::from);
        Self { full, shown }
    }
}

impl fmt::Display for ErrorPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.shown.display())
    }
}
