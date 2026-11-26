//! An import refuses a name whose skeleton equals another name's in its collection.

use std::fs;

use imagebank_core::ImportOptions;

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use support::{bank, owner, png, slug};

fn options(dry_run: bool) -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run,
    }
}

#[test]
fn a_name_confusable_with_an_existing_one_is_refused_and_named() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 61), &new_entry("cop"), &owner()).unwrap();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("сор.png"), png(8, 8, 62)).unwrap();
    let report = bank.import(&incoming, &options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (0, 1));
    let reason = &report.failures[0].reason;
    assert!(
        reason.contains("\"сор\"") && reason.contains("\"cop\""),
        "{reason}"
    );
}

#[test]
fn a_dry_run_refuses_the_same_confusable_name() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 63), &new_entry("cop"), &owner()).unwrap();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("сор.png"), png(8, 8, 64)).unwrap();
    let report = bank.import(&incoming, &options(true), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (0, 1));
}

#[test]
fn within_one_batch_the_second_confusable_name_is_refused_and_named() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("cop.png"), png(8, 8, 65)).unwrap();
    fs::write(batch.join("сор.png"), png(8, 8, 66)).unwrap();
    let report = bank.import(&incoming, &options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (1, 1));
    let reason = &report.failures[0].reason;
    assert!(
        reason.contains("\"сор\"") && reason.contains("\"cop\""),
        "{reason}"
    );
}

#[test]
fn a_name_that_only_resembles_nothing_is_imported_beside_an_existing_one() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 67), &new_entry("cop"), &owner()).unwrap();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("cat.png"), png(8, 8, 68)).unwrap();
    let report = bank.import(&incoming, &options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (1, 0));
}
