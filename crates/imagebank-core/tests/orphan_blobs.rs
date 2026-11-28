//! A refused add never leaves its blob behind, and never removes a blob another entry still uses.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;
use std::io;
use std::path::Path;

use entries::new_entry;
use imagebank_core::{Bank, BankError, ImportOptions, SearchQuery};
use support::{bank, owner, png, slug};

fn blob_count(data: &Path) -> io::Result<usize> {
    fn count(directory: &Path) -> io::Result<usize> {
        let mut total: usize = 0;
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            let files: usize = if path.is_dir() { count(&path)? } else { 1 };
            total = total.saturating_add(files);
        }
        Ok(total)
    }
    count(&data.join("blobs"))
}

fn stored(bank: &Bank) -> Result<Option<u64>, BankError> {
    Ok(bank.search(&SearchQuery::default())?.total)
}

#[test]
fn a_refused_confusable_upload_leaves_no_blob_behind() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 1), &new_entry("cop"), &owner()).unwrap();
    let data = directory.path().join("data");
    let before = blob_count(&data).unwrap();

    assert!(matches!(
        bank.add(png(8, 8, 2), &new_entry("сор"), &owner()),
        Err(BankError::Confusable { .. })
    ));

    assert_eq!(blob_count(&data).unwrap(), before);
    assert_eq!(stored(&bank).unwrap(), Some(1));
}

#[test]
fn a_refused_batch_import_leaves_no_blob_behind() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 1), &new_entry("cop"), &owner()).unwrap();
    let data = directory.path().join("data");
    let before = blob_count(&data).unwrap();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("сор.png"), png(8, 8, 2)).unwrap();
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    };

    let report = bank.import(&incoming, &options, &owner()).unwrap();

    assert_eq!((report.added, report.failures().len()), (0, 1));
    assert_eq!(blob_count(&data).unwrap(), before);
    assert_eq!(stored(&bank).unwrap(), Some(1));
}

#[test]
fn a_refused_add_of_identical_bytes_keeps_the_existing_blob() {
    let (directory, bank) = bank();
    let bytes = png(8, 8, 9);
    bank.add(bytes.clone(), &new_entry("cop"), &owner()).unwrap();
    let data = directory.path().join("data");
    let before = blob_count(&data).unwrap();

    assert!(matches!(
        bank.add(bytes.clone(), &new_entry("Cop"), &owner()),
        Err(BankError::Confusable { .. })
    ));

    assert_eq!(blob_count(&data).unwrap(), before);
    assert_eq!(stored(&bank).unwrap(), Some(1));
    assert!(matches!(
        bank.add(bytes, &new_entry("cop"), &owner()),
        Err(BankError::Conflict { .. })
    ));
}
