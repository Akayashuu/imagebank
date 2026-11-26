//! A lock file replaced while the bank is open must not silently stop excluding the bank's own writers.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;

use imagebank_core::{BankError, Refusal};

use entries::new_entry;
use support::{bank, owner, png};

#[test]
fn a_lock_file_recreated_while_the_bank_is_open_is_refused_by_add_and_gc() {
    let (directory, bank) = bank();
    let lock = directory.path().join("data").join("gc.lock");
    fs::remove_file(&lock).unwrap();
    fs::write(&lock, b"").unwrap();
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
