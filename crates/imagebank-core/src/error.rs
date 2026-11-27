use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::ErrorCode;
use thiserror::Error;

use crate::entry::EntryId;
use crate::error_path::ErrorPath;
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
    #[error("the name is already taken in the collection")]
    Conflict {
        /// The project of the collection.
        project: Slug,
        /// The collection holding the name.
        collection: Slug,
        /// The taken name.
        name: EntryName,
    },
    /// The name reads like another name in that collection once confusable characters are folded.
    #[error("the name reads like another name in the collection")]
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
    #[error("the index failed to {action}")]
    Database {
        /// What the index was doing.
        action: IndexAction,
        /// What the index reported.
        #[source]
        source: rusqlite::Error,
    },
    /// A schema migration refused a statement.
    #[error("migration {version} failed to run a statement")]
    Migration {
        /// The step that failed.
        version: i64,
        /// The SQLite result code, for the log only.
        code: ErrorCode,
        /// The SQLite extended result code, for the log only.
        extended_code: i32,
    },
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
            Self::Database {
                action: IndexAction::Statement,
                source: error,
            }
        }
    }
}

/// What the index was doing when a statement failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexAction {
    Open,
    Search,
    Count,
    Read,
    Add,
    Annotate,
    Describe,
    CreateProject,
    Statement,
}

impl fmt::Display for IndexAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Open => "open",
            Self::Search => "search",
            Self::Count => "count",
            Self::Read => "read",
            Self::Add => "add an entry",
            Self::Annotate => "annotate an entry",
            Self::Describe => "describe a collection",
            Self::CreateProject => "create a project",
            Self::Statement => "run a statement",
        })
    }
}

impl BankError {
    pub(crate) fn io(action: FileAction, path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = ErrorPath::from(path.into());
        move |source| Self::Io { action, path, source }
    }

    pub(crate) fn import_reason(&self) -> String {
        if let Self::Io { action, .. } = self {
            return action.reason().to_owned();
        }
        if let Self::Input(input) = self {
            return input.import_reason();
        }
        self.to_string()
    }

    pub(crate) fn during(self, action: IndexAction) -> Self {
        if let Self::Database {
            action: IndexAction::Statement,
            source,
        } = self
        {
            Self::Database { action, source }
        } else {
            self
        }
    }

    pub(crate) fn in_migration(self, version: i64) -> Self {
        if let Self::Database {
            action: IndexAction::Statement,
            source,
        } = self
        {
            let (code, extended_code) = sqlite_codes(&source);
            Self::Migration {
                version,
                code,
                extended_code,
            }
        } else {
            self
        }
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
            | Self::Database { .. }
            | Self::Migration { .. }
            | Self::Corrupt { .. }
            | Self::Integrity { .. }
            | Self::Refused { .. }) => other,
        }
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

impl FileAction {
    fn reason(self) -> &'static str {
        match self {
            Self::Read => "the file cannot be read",
            Self::Write => "the file cannot be written",
            Self::CreateDir => "the directory cannot be created",
            Self::List => "the directory cannot be listed",
            Self::Remove => "the file cannot be removed",
            Self::Lock => "the lock file cannot be opened",
        }
    }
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
            Self::Project(_) => f.write_str("the project"),
            Self::Collection { .. } => f.write_str("the collection"),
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
    #[error("a rating is a whole number from 0 to 5")]
    RatingText,
    /// A status that is not one of the four.
    #[error("this is not a status: use unreviewed, keep, maybe or reject")]
    Status,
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
    /// A search cursor that was not taken from a previous page.
    #[error("`after` is not a search cursor, pass the `next` of a previous page")]
    Cursor,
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
    /// A folder to import that holds more entries than the scan admits.
    #[error("more than {limit} entries under the folder, the import is refused")]
    ScanTooLarge {
        /// The admitted number of entries.
        limit: usize,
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
    fn import_reason(&self) -> String {
        if let Self::NotARegularFile { .. } = self {
            return "the file is not a regular file".to_owned();
        }
        if let Self::FileTooLarge { limit, .. } = self {
            return format!("the file is larger than the {limit} byte limit");
        }
        if let Self::NothingToImport { .. } = self {
            return "the directory holds no image to import".to_owned();
        }
        self.to_string()
    }

    pub(crate) fn rebased(self, base: &Path, root: &Path) -> Self {
        match self {
            Self::ScanTooLarge { limit } => Self::ScanTooLarge { limit },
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
            | Self::RatingText
            | Self::Status
            | Self::Limit { .. }
            | Self::TooManyFilters { .. }
            | Self::CollectionWithoutProject
            | Self::NotAnObject { .. }
            | Self::Cursor
            | Self::NoName { .. }
            | Self::TooManyTags { .. }
            | Self::TooManyTagsOnEntry { .. }
            | Self::TextTooLong { .. }
            | Self::OptionsTooDeep { .. }
            | Self::NoteTooLong { .. }) => other,
        }
    }
}

fn sqlite_codes(source: &rusqlite::Error) -> (ErrorCode, i32) {
    source
        .sqlite_error()
        .map_or((ErrorCode::Unknown, 0), |error| (error.code, error.extended_code))
}
