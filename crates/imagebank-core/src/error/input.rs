use std::path::Path;

use thiserror::Error;

use crate::error_path::ErrorPath;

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
    /// A change that carries a note to write and a note to write only when none is held.
    #[error("`note` and `note_if_empty` cannot be given together")]
    TwoNotes,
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
    pub(super) fn import_reason(&self) -> String {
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
            | Self::NoteTooLong { .. }
            | Self::TwoNotes) => other,
        }
    }
}
