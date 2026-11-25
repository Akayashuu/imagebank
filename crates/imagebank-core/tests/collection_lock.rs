//! A collection in flight and a gc run exclude each other.

use std::fs;

use imagebank_core::{Actor, AnnotationChange, Bank, Generation, NewEntry, Origin, Slug};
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

#[test]
fn an_add_waits_while_a_collection_holds_the_bank() {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;
    let (directory, bank) = bank();
    let collection = fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(directory.path().join("data/gc.lock"))
        .unwrap();
    collection.lock().unwrap();
    let (done, finished) = mpsc::channel();
    let early = thread::scope(|scope| {
        scope.spawn(|| {
            bank.add(&png(32, 32, 2), &new_entry("octopus"), &owner())
                .unwrap();
            done.send(()).unwrap();
        });
        let early = finished.recv_timeout(Duration::from_millis(200)).is_ok();
        drop(collection);
        if !early {
            finished.recv().unwrap();
        }
        early
    });
    assert!(!early, "an add must wait for a running collection");
}

#[test]
fn a_collection_waits_while_an_add_holds_the_bank() {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;
    let (directory, bank) = bank();
    let add = fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(directory.path().join("data/gc.lock"))
        .unwrap();
    add.lock_shared().unwrap();
    let (done, finished) = mpsc::channel();
    let early = thread::scope(|scope| {
        scope.spawn(|| {
            bank.collect_garbage().unwrap();
            done.send(()).unwrap();
        });
        let early = finished.recv_timeout(Duration::from_millis(200)).is_ok();
        drop(add);
        if !early {
            finished.recv().unwrap();
        }
        early
    });
    assert!(!early, "a collection must wait for an add in flight");
}
