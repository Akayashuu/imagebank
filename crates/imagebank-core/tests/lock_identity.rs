//! A data directory replaced while the bank is open must not silently stop excluding the bank's own writers.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;

use imagebank_core::{BankError, Refusal};

use entries::new_entry;
use support::{bank, owner, png};

#[test]
fn a_data_directory_replaced_while_the_bank_is_open_is_refused_by_add_and_gc() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    fs::rename(&data, directory.path().join("moved")).unwrap();
    fs::create_dir(&data).unwrap();
    assert!(matches!(
        bank.add(png(32, 32, 1), &new_entry("octopus"), &owner()),
        Err(BankError::Refused {
            refusal: Refusal::Replaced,
            ..
        })
    ));
    assert!(matches!(
        bank.collect_garbage(),
        Err(BankError::Refused {
            refusal: Refusal::Replaced,
            ..
        })
    ));
}
