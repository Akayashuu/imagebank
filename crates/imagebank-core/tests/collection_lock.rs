//! A collection in flight and a gc run exclude each other.

use std::fs;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use imagebank_core::{
    Actor, AnnotationChange, Bank, BankError, Generation, NewEntry, Origin, SHARED_LOCK_WAIT, Slug,
};
use tempfile::TempDir;

#[cfg(test)]
fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
fn slug(text: &str) -> Slug {
    text.parse().unwrap()
}

#[cfg(test)]
fn owner() -> Actor {
    "owner".parse().unwrap()
}

#[cfg(test)]
fn new_entry(name: &str) -> NewEntry {
    NewEntry {
        project: slug("enderbot"),
        collection: slug("pets"),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: Some(Generation {
            prompt: Some(format!("a purple {name}")),
            seed: Some(7),
            ..Generation::by(slug("pixellab"))
        }),
        annotation: AnnotationChange::default(),
    }
}

#[cfg(test)]
fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}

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
