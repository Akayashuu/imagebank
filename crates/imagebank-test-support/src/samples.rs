use std::io;
use std::num::TryFromIntError;
use std::time::Duration;

use imagebank_core::{
    Bank, BankError, EntryName, FileAction, ImageFormat, InvalidHash, InvalidInput, InvalidName, Missing,
    NameKind, Refusal, Slug, StructureFault, UnsupportedImage,
};
use rusqlite::{ErrorCode, ffi};
use thiserror::Error;

use crate::coverage::Coverage;
use crate::host_text::HostText;

/// Why the samples could not be built.
#[derive(Debug, Error)]
pub enum SampleError {
    /// A sample name does not parse.
    #[error("a sample name does not parse")]
    Name(#[from] InvalidName),
    /// The scratch bank could not be made.
    #[error("the scratch bank could not be made")]
    Scratch(#[from] io::Error),
    /// The scratch bank did not open.
    #[error("the scratch bank did not open")]
    Bank(#[from] BankError),
    /// An export to a target that names no folder was accepted.
    #[error("an export to a target that names no folder was accepted")]
    ExportAccepted,
    /// A value that cannot fit fitted.
    #[error("a value that cannot fit fitted")]
    Fits,
    /// A family of variants has no sample for one of them.
    #[error("a variant of {family} has no sample")]
    Uncovered {
        /// The enum missing a sample.
        family: &'static str,
    },
}

/// One error of every variant a reply can carry.
#[derive(Debug)]
pub struct ErrorSamples {
    errors: Vec<BankError>,
}

impl ErrorSamples {
    /// Builds one sample of every variant from a host path and OS text.
    ///
    /// # Errors
    ///
    /// Returns [`SampleError`] when a sample cannot be built, or when a
    /// variant has no sample.
    pub fn build() -> Result<Self, SampleError> {
        let mut errors = Self::banks()?;
        errors.extend(Self::inputs().into_iter().map(BankError::Input));
        errors.extend(Self::images()?.into_iter().map(BankError::Image));
        errors.push(Self::refused_export()?);
        Coverage::check(&errors)?;
        Ok(Self { errors })
    }

    /// The samples.
    pub fn into_errors(self) -> Vec<BankError> {
        self.errors
    }

    fn sqlite_failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(
            ffi::Error::new(code),
            Some(format!(
                "unable to open {}/index.db: {}",
                HostText::DIRECTORY,
                HostText::OS_TEXT
            )),
        )
    }

    fn os_failure() -> io::Error {
        io::Error::other(format!(
            "{}/blobs: Permission denied ({})",
            HostText::DIRECTORY,
            HostText::OS_TEXT
        ))
    }

    fn refused_export() -> Result<BankError, SampleError> {
        let directory = tempfile::tempdir()?;
        let bank = Bank::open(directory.path().join("bank"))?;
        let project: Slug = "pets".parse()?;
        let collection: Slug = "dice".parse()?;
        match bank.export(&project, &collection, &HostText::path("..")) {
            Ok(_) => Err(SampleError::ExportAccepted),
            Err(error) => Ok(error),
        }
    }

    fn overflow() -> Result<TryFromIntError, SampleError> {
        u32::try_from(u64::MAX).err().ok_or(SampleError::Fits)
    }

    fn inputs() -> Vec<InvalidInput> {
        vec![
            InvalidInput::Rating { rating: 9 },
            InvalidInput::RatingText,
            InvalidInput::Status,
            InvalidInput::Limit { limit: 0, max: 100 },
            InvalidInput::TooManyFilters {
                what: "tags",
                count: 99,
                max: 32,
            },
            InvalidInput::CollectionWithoutProject,
            InvalidInput::NotAnObject { what: "metadata" },
            InvalidInput::Cursor,
            InvalidInput::NoName {
                file: "casino".to_owned(),
            },
            InvalidInput::ExportTarget {
                path: HostText::path("out").into(),
            },
            InvalidInput::TooManyTags { count: 99, max: 32 },
            InvalidInput::TooManyTagsOnEntry { count: 99, max: 32 },
            InvalidInput::TextTooLong {
                field: "prompt",
                bytes: 99,
                max: 32,
            },
            InvalidInput::OptionsTooDeep { max: 32 },
            InvalidInput::NoteTooLong { bytes: 99, max: 32 },
            InvalidInput::TwoNotes,
            InvalidInput::ScanTooLarge { limit: 10 },
            InvalidInput::NothingToImport {
                path: HostText::path("batch").into(),
            },
            InvalidInput::NotARegularFile {
                path: HostText::path("fifo.png").into(),
            },
            InvalidInput::FileTooLarge {
                path: HostText::path("huge.png").into(),
                limit: 10,
            },
        ]
    }

    fn images() -> Result<Vec<UnsupportedImage>, SampleError> {
        Ok(vec![
            UnsupportedImage::TooLarge { bytes: 99 },
            UnsupportedImage::Format,
            UnsupportedImage::Header,
            UnsupportedImage::Structure {
                format: ImageFormat::Png,
                reason: StructureFault::Checksum,
            },
            UnsupportedImage::Dimensions(Self::overflow()?),
            UnsupportedImage::ZeroSize { width: 0, height: 1 },
            UnsupportedImage::TooManyPixels {
                width: 99_999,
                height: 99_999,
            },
        ])
    }

    fn banks() -> Result<Vec<BankError>, SampleError> {
        let project: Slug = "pets".parse()?;
        let collection: Slug = "dice".parse()?;
        let name: EntryName = "casino".parse()?;
        Ok(vec![
            BankError::Name(InvalidName::Empty { kind: NameKind::Slug }),
            BankError::Hash(InvalidHash),
            BankError::NotFound(Missing::Project(project.clone())),
            BankError::Conflict {
                project: project.clone(),
                collection: collection.clone(),
                name: name.clone(),
            },
            BankError::Confusable {
                project,
                collection,
                name,
                other: "cas1no".to_owned(),
            },
            BankError::from(Self::sqlite_failure(ffi::SQLITE_BUSY)),
            BankError::Held {
                waited: Duration::from_secs(1),
            },
            BankError::Io {
                action: FileAction::Write,
                path: HostText::path("blobs/ab/hash.png").into(),
                source: Self::os_failure(),
            },
            BankError::Integrity {
                path: HostText::path("blobs/ab/hash.png").into(),
            },
            BankError::Integrity {
                path: HostText::relative_path("blobs/ab/hash.png").into(),
            },
            BankError::Io {
                action: FileAction::Write,
                path: HostText::relative_path("blobs/ab/hash.png").into(),
                source: Self::os_failure(),
            },
            BankError::Refused {
                path: HostText::path("allowed/casino.png").into(),
                refusal: Refusal::NotADirectory,
            },
            BankError::from(Self::sqlite_failure(ffi::SQLITE_CANTOPEN)),
            BankError::Migration {
                version: 3,
                code: ErrorCode::CannotOpen,
                extended_code: 14,
            },
            BankError::Corrupt {
                reason: "format `tiff`".to_owned(),
            },
        ])
    }
}
