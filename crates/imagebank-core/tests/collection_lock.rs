//! A collection in flight and a gc run exclude each other.

use std::fs;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use imagebank_core::{BankError, SHARED_LOCK_WAIT};
use tempfile::TempDir;

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use support::{bank, owner, png};

const WINDOW: Duration = Duration::from_secs(1);
const RELEASE_LIMIT: Duration = Duration::from_secs(10);

#[cfg(test)]
fn hold_window(control: Duration) -> Duration {
    control
        .checked_mul(10)
        .unwrap_or(RELEASE_LIMIT)
        .clamp(WINDOW, RELEASE_LIMIT)
}

#[cfg(test)]
fn spawn_op<'scope, 'env, F>(scope: &'scope thread::Scope<'scope, 'env>, op: F) -> Receiver<()>
where
    F: FnOnce() + Send + 'scope,
{
    let (done, finished) = mpsc::channel();
    scope.spawn(move || {
        op();
        done.send(()).unwrap();
    });
    finished
}

#[cfg(test)]
fn lock_file(directory: &TempDir) -> fs::File {
    fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(directory.path().join("data/gc.lock"))
        .unwrap()
}

#[test]
fn an_add_waits_while_a_collection_holds_the_bank() {
    let (directory, bank) = bank();
    thread::scope(|scope| {
        let started = Instant::now();
        let control = spawn_op(scope, || {
            bank.add(png(32, 32, 2), &new_entry("octopus"), &owner()).unwrap();
        });
        assert!(
            control.recv_timeout(WINDOW).is_ok(),
            "the control add must finish within the window"
        );
        let lock_window = hold_window(started.elapsed());
        let collection = lock_file(&directory);
        collection.lock().unwrap();
        let held = spawn_op(scope, || {
            bank.add(png(32, 32, 3), &new_entry("squid"), &owner()).unwrap();
        });
        let finished_while_held = held.recv_timeout(lock_window).is_ok();
        drop(collection);
        let released = finished_while_held || held.recv_timeout(RELEASE_LIMIT).is_ok();
        assert!(
            released,
            "the add must finish once the collection releases the bank"
        );
        assert!(!finished_while_held, "an add must wait for a running collection");
    });
}

#[test]
fn a_collection_waits_while_an_add_holds_the_bank() {
    let (directory, bank) = bank();
    thread::scope(|scope| {
        let started = Instant::now();
        let control = spawn_op(scope, || {
            bank.collect_garbage().unwrap();
        });
        assert!(
            control.recv_timeout(WINDOW).is_ok(),
            "the control collection must finish within the window"
        );
        let lock_window = hold_window(started.elapsed());
        let add = lock_file(&directory);
        add.lock_shared().unwrap();
        let held = spawn_op(scope, || {
            bank.collect_garbage().unwrap();
        });
        let finished_while_held = held.recv_timeout(lock_window).is_ok();
        drop(add);
        let released = finished_while_held || held.recv_timeout(RELEASE_LIMIT).is_ok();
        assert!(
            released,
            "the collection must finish once the add releases the bank"
        );
        assert!(
            !finished_while_held,
            "a collection must wait for an add in flight"
        );
    });
}

#[test]
fn the_bank_lock_file_excludes_other_descriptors() {
    let (directory, _bank) = bank();
    let first = lock_file(&directory);
    let second = lock_file(&directory);
    first.lock_shared().unwrap();
    assert!(
        matches!(second.try_lock(), Err(fs::TryLockError::WouldBlock)),
        "an exclusive lock must not be granted while a shared lock is held"
    );
    first.unlock().unwrap();
    first.lock().unwrap();
    assert!(
        matches!(second.try_lock_shared(), Err(fs::TryLockError::WouldBlock)),
        "a shared lock must not be granted while an exclusive lock is held"
    );
}

#[test]
fn an_add_gives_up_once_its_wait_runs_out_behind_a_collection() {
    let (directory, bank) = bank();
    let collection = lock_file(&directory);
    collection.lock().unwrap();
    let started = Instant::now();
    let outcome = bank.add(png(32, 32, 4), &new_entry("crab"), &owner());
    let elapsed = started.elapsed();
    assert!(
        matches!(outcome, Err(BankError::Held { waited }) if waited == SHARED_LOCK_WAIT),
        "an add behind a held bank must answer Held once its wait is over"
    );
    assert!(
        elapsed >= SHARED_LOCK_WAIT && elapsed < SHARED_LOCK_WAIT + RELEASE_LIMIT,
        "the add must return at its deadline, not block, took {elapsed:?}"
    );
}
