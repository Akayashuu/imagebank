use std::fmt;
use std::io;
use std::path::PathBuf;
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
    #[error("cannot {action} {}", path.display())]
    Io {
        /// What was being done.
        action: FileAction,
        /// The file or directory.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// A stored image whose bytes do not hash to the name it is stored under.
    #[error("{} does not hold the bytes its name gives, it is refused", path.display())]
    Integrity {
        /// The stored file.
        path: PathBuf,
    },
    /// A path in the data directory the bank refuses to use.
    #[error("refusing {}: it {refusal}", path.display())]
    Refused {
        /// The path refused.
        path: PathBuf,
        /// Why the path is refused.
        refusal: Refusal,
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
        let path = path.into();
        move |source| Self::Io { action, path, source }
    }

    pub(crate) fn corrupt(reason: impl fmt::Display) -> Self {
        Self::Corrupt {
            reason: reason.to_string(),
        }
    }
}

/// Why the bank refuses a path in its data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The path is a symbolic link, which the bank never follows.
    Link,
    /// The path is not a directory.
    NotADirectory,
    /// The path belongs to another user than the one running the bank.
    NotOwned,
    /// The path was replaced after the bank opened it, so its lock would not exclude the bank's own.
    Replaced,
    /// The path is on a network filesystem, whose locks and renames the bank cannot rely on.
    NetworkFilesystem,
    /// The path is not a regular file, so it cannot be the bank's database.
    NotRegular,
    /// The path has another name in the filesystem, so writing it would write that name too.
    Linked,
    /// The path is readable or writable by users other than its owner.
    NotPrivate,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Link => "is a symbolic link",
            Self::NotADirectory => "is not a directory",
            Self::NotOwned => "is not owned by the current user",
            Self::Replaced => "was replaced while the bank was open",
            Self::NetworkFilesystem => "is on a network filesystem, which the bank does not support",
            Self::NotRegular => "is not a regular file",
            Self::Linked => "has another name in the filesystem",
            Self::NotPrivate => "is not private to its owner",
        })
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
    #[error("{} is not empty, export into a new directory", path.display())]
    ExportTarget {
        /// The directory.
        path: PathBuf,
    },
    /// An export target that names no folder of its own, so it cannot be replaced.
    #[error("{} names no folder of its own, give the new directory's name", path.display())]
    ExportTargetUnnamed {
        /// The target as given.
        path: PathBuf,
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
    /// A note longer than the bank stores.
    #[error("a note holds at most {max} bytes, not {bytes}")]
    NoteTooLong {
        /// The bytes the note holds.
        bytes: usize,
        /// The most a note may hold.
        max: usize,
    },
    /// A folder to import that holds more entries than the scan admits.
    #[error("more than {limit} entries under the folder, the import is refused")]
    ScanTooLarge {
        /// The admitted number of entries.
        limit: usize,
    },
    /// A directory to import that holds no image.
    #[error("{} holds no image to import", path.display())]
    NothingToImport {
        /// The directory.
        path: PathBuf,
    },
    /// A file to read that is not a regular file, such as a device, a pipe or a folder.
    #[error("{} is not a regular file", path.display())]
    NotARegularFile {
        /// The file as given.
        path: PathBuf,
    },
    /// A file to read that is larger than the bank reads for its kind.
    #[error("{} is larger than the {limit} byte limit", path.display())]
    FileTooLarge {
        /// The file as given.
        path: PathBuf,
        /// The largest size read, in bytes.
        limit: u64,
    },
}
