//! The image bank: stores images once, with how they were made and what people think of them.
//!
//! Image bytes live as immutable files named by their SHA-256; everything
//! else lives in one `SQLite` index. [`Bank`] holds every use case, and the
//! HTTP server, the MCP server and the command line all call it.
//!
//! ```
//! use imagebank_core::{Actor, Bank, SearchQuery};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let directory = tempfile::tempdir()?;
//! let bank = Bank::open(directory.path())?;
//! let page = bank.search(&SearchQuery::default())?;
//! assert_eq!(page.total, Some(0));
//! let _owner: Actor = "owner".parse()?;
//! # Ok(())
//! # }
//! ```

mod added;
mod annotation;
mod author;
mod bank;
mod blob;
mod catalog;
mod confusables;
mod entry;
mod error;
mod error_path;
mod export;
mod file;
mod image;
mod import;
mod listing;
mod lock;
mod name;
mod private_file;
mod refusal;
mod report;
mod root;
mod staged;
mod text;

pub use annotation::{
    Annotation, AnnotationChange, MAX_NOTE_BYTES, MAX_TAGS_PER_CHANGE, MAX_TAGS_PER_ENTRY, Rating, Status,
};
pub use author::{Author, Door};
pub use bank::{Added, Bank, EXCLUSIVE_LOCK_WAIT, SHARED_LOCK_WAIT, SWEEP_DRAIN_DEADLINE};
pub use blob::GcReport;
pub use entry::{Entry, EntryId, Generation, InvalidEntryId, NewEntry, Origin, source_label};
pub use error::{BankError, FileAction, InvalidInput, Missing, Refusal};
pub use export::ExportReport;
pub use file::{HeldRoot, read_at_most};
pub use image::{
    ImageFormat, ImageHash, ImageInfo, InvalidHash, MAX_IMAGE_BYTES, MAX_IMAGE_PIXELS, MAX_IMAGE_SIDE,
    StructureFault, UnsupportedImage,
};
pub use import::secrets::Redaction;
pub use import::{DroppedKeys, ImportFailure, ImportOptions, ImportReport};
pub use listing::{
    CollectionSummary, Cursor, DEFAULT_PAGE, JournalField, JournalRow, MAX_FILTER_VALUES, MAX_PAGE,
    ProjectCollections, ProjectSummary, SearchPage, SearchQuery,
};
pub use name::{Actor, EntryName, InvalidName, NameKind, Slug};
pub use report::Report;
pub use text::{
    MAX_DESCRIPTION_BYTES, MAX_OPTIONS_BYTES, MAX_OPTIONS_DEPTH, MAX_PROMPT_BYTES, MAX_SEARCH_TEXT_BYTES,
    MAX_SOURCE_PATH_BYTES,
};
