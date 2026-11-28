//! One sample of every error a reply can carry, each built from a host path and OS text.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use imagebank_core::{
    Bank, BankError, FileAction, ImageFormat, InvalidHash, InvalidInput, InvalidName, Missing, NameKind,
    Refusal, StructureFault, UnsupportedImage,
};
use rusqlite::{ErrorCode, ffi};

#[cfg(test)]
const HOST_DIRECTORY: &str = "/srv/host-secret";

#[cfg(test)]
const OS_TEXT: &str = "os error 13";

#[cfg(test)]
const BANK_VARIANTS: usize = 15;

#[cfg(test)]
const INPUT_VARIANTS: usize = 20;

#[cfg(test)]
const IMAGE_VARIANTS: usize = 7;

#[cfg(test)]
fn host_path(file: &str) -> PathBuf {
    PathBuf::from(HOST_DIRECTORY).join(file)
}

#[cfg(test)]
fn sqlite_failure(code: i32) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        ffi::Error::new(code),
        Some(format!("unable to open {HOST_DIRECTORY}/index.db: {OS_TEXT}")),
    )
}

#[cfg(test)]
fn os_failure() -> io::Error {
    io::Error::other(format!("{HOST_DIRECTORY}/blobs: Permission denied ({OS_TEXT})"))
}

#[cfg(test)]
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
            path: host_path("out").into(),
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
        InvalidInput::ScanTooLarge { limit: 10 },
        InvalidInput::NothingToImport {
            path: host_path("batch").into(),
        },
        InvalidInput::NotARegularFile {
            path: host_path("fifo.png").into(),
        },
        InvalidInput::FileTooLarge {
            path: host_path("huge.png").into(),
            limit: 10,
        },
    ]
}

#[cfg(test)]
fn refused_export() -> BankError {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("bank")).unwrap();
    let project = "pets".parse().unwrap();
    let collection = "dice".parse().unwrap();
    bank.export(&project, &collection, &host_path("..")).unwrap_err()
}

#[cfg(test)]
fn images() -> Vec<UnsupportedImage> {
    vec![
        UnsupportedImage::TooLarge { bytes: 99 },
        UnsupportedImage::Format,
        UnsupportedImage::Header,
        UnsupportedImage::Structure {
            format: ImageFormat::Png,
            reason: StructureFault::Checksum,
        },
        UnsupportedImage::Dimensions(u32::try_from(u64::MAX).unwrap_err()),
        UnsupportedImage::ZeroSize { width: 0, height: 1 },
        UnsupportedImage::TooManyPixels {
            width: 99_999,
            height: 99_999,
        },
    ]
}

#[cfg(test)]
fn banks() -> Vec<BankError> {
    vec![
        BankError::Name(InvalidName::Empty { kind: NameKind::Slug }),
        BankError::Hash(InvalidHash),
        BankError::NotFound(Missing::Project("pets".parse().unwrap())),
        BankError::Conflict {
            project: "pets".parse().unwrap(),
            collection: "dice".parse().unwrap(),
            name: "casino".parse().unwrap(),
        },
        BankError::Confusable {
            project: "pets".parse().unwrap(),
            collection: "dice".parse().unwrap(),
            name: "casino".parse().unwrap(),
            other: "cas1no".to_owned(),
        },
        BankError::from(sqlite_failure(ffi::SQLITE_BUSY)),
        BankError::Held {
            waited: Duration::from_secs(1),
        },
        BankError::Io {
            action: FileAction::Write,
            path: host_path("blobs/ab/hash.png").into(),
            source: os_failure(),
        },
        BankError::Integrity {
            path: host_path("blobs/ab/hash.png").into(),
        },
        BankError::Refused {
            path: host_path("allowed/casino.png").into(),
            refusal: Refusal::NotADirectory,
        },
        BankError::from(sqlite_failure(ffi::SQLITE_CANTOPEN)),
        BankError::Migration {
            version: 3,
            code: ErrorCode::CannotOpen,
            extended_code: 14,
        },
        BankError::Corrupt {
            reason: "format `tiff`".to_owned(),
        },
    ]
}

#[cfg(test)]
pub(crate) fn every_error() -> Vec<BankError> {
    let mut errors = banks();
    errors.extend(inputs().into_iter().map(BankError::Input));
    errors.extend(images().into_iter().map(BankError::Image));
    errors.push(refused_export());
    assert_covers_every_variant(&errors);
    errors
}

#[cfg(test)]
fn assert_covers_every_variant(errors: &[BankError]) {
    let banks: BTreeSet<usize> = errors.iter().map(bank_variant).collect();
    let inputs: BTreeSet<usize> = errors.iter().filter_map(input_variant).collect();
    let images: BTreeSet<usize> = errors.iter().filter_map(image_variant).collect();
    assert_eq!(banks, (0..BANK_VARIANTS).collect());
    assert_eq!(inputs, (0..INPUT_VARIANTS).collect());
    assert_eq!(images, (0..IMAGE_VARIANTS).collect());
}

#[cfg(test)]
fn bank_variant(error: &BankError) -> usize {
    match error {
        BankError::Name(_) => 0,
        BankError::Hash(_) => 1,
        BankError::Image(_) => 2,
        BankError::Input(_) => 3,
        BankError::NotFound(_) => 4,
        BankError::Conflict { .. } => 5,
        BankError::Confusable { .. } => 6,
        BankError::Busy(_) => 7,
        BankError::Held { .. } => 8,
        BankError::Io { .. } => 9,
        BankError::Integrity { .. } => 10,
        BankError::Refused { .. } => 11,
        BankError::Database { .. } => 12,
        BankError::Migration { .. } => 13,
        BankError::Corrupt { .. } => 14,
    }
}

#[cfg(test)]
fn input_variant(error: &BankError) -> Option<usize> {
    let BankError::Input(input) = error else {
        return None;
    };
    Some(match input {
        InvalidInput::Rating { .. } => 0,
        InvalidInput::RatingText => 1,
        InvalidInput::Status => 2,
        InvalidInput::Limit { .. } => 3,
        InvalidInput::TooManyFilters { .. } => 4,
        InvalidInput::CollectionWithoutProject => 5,
        InvalidInput::NotAnObject { .. } => 6,
        InvalidInput::Cursor => 7,
        InvalidInput::NoName { .. } => 8,
        InvalidInput::ExportTarget { .. } => 9,
        InvalidInput::ExportTargetUnnamed { .. } => 10,
        InvalidInput::TooManyTags { .. } => 11,
        InvalidInput::TooManyTagsOnEntry { .. } => 12,
        InvalidInput::TextTooLong { .. } => 13,
        InvalidInput::OptionsTooDeep { .. } => 14,
        InvalidInput::NoteTooLong { .. } => 15,
        InvalidInput::ScanTooLarge { .. } => 16,
        InvalidInput::NothingToImport { .. } => 17,
        InvalidInput::NotARegularFile { .. } => 18,
        InvalidInput::FileTooLarge { .. } => 19,
    })
}

#[cfg(test)]
fn image_variant(error: &BankError) -> Option<usize> {
    let BankError::Image(image) = error else {
        return None;
    };
    Some(match image {
        UnsupportedImage::TooLarge { .. } => 0,
        UnsupportedImage::Format => 1,
        UnsupportedImage::Header => 2,
        UnsupportedImage::Structure { .. } => 3,
        UnsupportedImage::Dimensions(_) => 4,
        UnsupportedImage::ZeroSize { .. } => 5,
        UnsupportedImage::TooManyPixels { .. } => 6,
    })
}

#[cfg(test)]
pub(crate) fn assert_no_host_text(shape: &str, rendered: &str) {
    assert!(
        !rendered.contains(HOST_DIRECTORY),
        "{shape} leaks the host directory: {rendered}"
    );
    assert!(
        !rendered.contains("host-secret"),
        "{shape} leaks the host directory: {rendered}"
    );
    assert!(!rendered.contains(OS_TEXT), "{shape} leaks OS text: {rendered}");
    assert!(
        !rendered.contains("Permission denied"),
        "{shape} leaks OS text: {rendered}"
    );
}
