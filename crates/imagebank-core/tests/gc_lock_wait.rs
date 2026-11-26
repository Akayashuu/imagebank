//! A collection waits a bounded time for the bank's other writers, then gives up.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs::OpenOptions;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use imagebank_core::{BankError, EXCLUSIVE_LOCK_WAIT};

use entries::new_entry;
use support::{bank, owner, png};

#[test]
fn a_collection_held_out_by_a_writer_fails_after_its_bounded_wait() {
    let (directory, bank) = bank();
    bank.add(png(32, 32, 1), &new_entry("octopus"), &owner()).unwrap();
    let holder = OpenOptions::new()
        .read(true)
        .open(directory.path().join("data").join("gc.lock"))
        .unwrap();
    holder.lock_shared().unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(bank.collect_garbage()));
    let outcome = receiver.recv_timeout(EXCLUSIVE_LOCK_WAIT + Duration::from_secs(30));
    assert!(matches!(
        outcome,
        Ok(Err(BankError::Held { waited })) if waited == EXCLUSIVE_LOCK_WAIT
    ));
}
