//! Stored images are checked against their hash before they leave the bank, and are never written through a link.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use imagebank_core::{BankError, MAX_IMAGE_BYTES, Refusal};
use walkdir::WalkDir;

use entries::new_entry;
use support::{bank, owner, png, slug};

#[cfg(test)]
fn stored_blob(data: &Path, hash: &str) -> PathBuf {
    WalkDir::new(data.join("blobs"))
        .into_iter()
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(hash))
        })
        .unwrap()
}

#[test]
fn a_stored_file_over_the_image_limit_is_refused_as_too_large() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let added = bank.add(png(32, 32, 1), &new_entry("octopus"), &owner()).unwrap();
    let blob = stored_blob(&data, &added.image.hash.to_string());
    fs::write(&blob, vec![0_u8; MAX_IMAGE_BYTES + 1]).unwrap();
    assert!(matches!(
        bank.image(&added.image.hash),
        Err(BankError::Io { ref source, .. }) if source.kind() == io::ErrorKind::InvalidData
    ));
    assert!(matches!(
        bank.open_image(&added.image.hash),
        Err(BankError::Io { ref source, .. }) if source.kind() == io::ErrorKind::InvalidData
    ));
}

#[test]
fn a_stored_image_that_no_longer_hashes_to_its_name_is_refused_on_every_read() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let added = bank.add(png(32, 32, 1), &new_entry("octopus"), &owner()).unwrap();
    let blob = stored_blob(&data, &added.image.hash.to_string());
    fs::write(&blob, png(32, 32, 2)).unwrap();
    assert!(matches!(
        bank.image(&added.image.hash),
        Err(BankError::Integrity { .. })
    ));
    assert!(matches!(
        bank.open_image(&added.image.hash),
        Err(BankError::Integrity { .. })
    ));
    assert!(matches!(
        bank.export(&slug("enderbot"), &slug("pets"), &directory.path().join("out")),
        Err(BankError::Integrity { .. })
    ));
    assert!(!directory.path().join("out").exists());
}

#[test]
fn a_stored_image_replaced_by_a_link_is_refused_and_its_target_is_left_alone() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    let blob = stored_blob(&data, &added.image.hash.to_string());
    let outside = directory.path().join("outside.png");
    fs::write(&outside, png(32, 32, 9)).unwrap();
    fs::remove_file(&blob).unwrap();
    symlink(&outside, &blob).unwrap();
    assert!(matches!(
        bank.image(&added.image.hash),
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert_eq!(fs::read(&outside).unwrap(), png(32, 32, 9));
}

#[test]
fn adding_an_image_over_a_linked_copy_replaces_the_link_and_leaves_its_target_alone() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    let blob = stored_blob(&data, &added.image.hash.to_string());
    let outside = directory.path().join("outside.png");
    fs::write(&outside, png(32, 32, 9)).unwrap();
    fs::remove_file(&blob).unwrap();
    symlink(&outside, &blob).unwrap();
    bank.add(&bytes, &new_entry("squid"), &owner()).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), png(32, 32, 9));
    assert!(!fs::symlink_metadata(&blob).unwrap().file_type().is_symlink());
    assert_eq!(bank.image(&added.image.hash).unwrap().1, bytes);
}

#[test]
fn adding_the_same_image_again_replaces_a_tampered_stored_copy() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    fs::write(stored_blob(&data, &added.image.hash.to_string()), png(32, 32, 2)).unwrap();
    bank.add(&bytes, &new_entry("squid"), &owner()).unwrap();
    assert_eq!(bank.image(&added.image.hash).unwrap().1, bytes);
}

#[test]
fn a_stored_image_replaced_by_a_fifo_is_refused_without_waiting_for_a_writer() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    let hash = added.image.hash;
    let blob = stored_blob(&data, &hash.to_string());
    fs::remove_file(&blob).unwrap();
    assert!(Command::new("mkfifo").arg(&blob).status().unwrap().success());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let image_refused = matches!(bank.image(&hash), Err(BankError::Integrity { .. }));
        let open_refused = matches!(bank.open_image(&hash), Err(BankError::Integrity { .. }));
        let added_again = bank.add(&bytes, &new_entry("squid"), &owner()).is_ok();
        let repaired = bank.image(&hash).is_ok_and(|(_, stored)| stored == bytes);
        sender
            .send((image_refused, open_refused, added_again, repaired))
            .unwrap();
        drop(directory);
    });
    let outcome = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("a read or an add of a FIFO blob waited for a writer");
    assert_eq!(outcome, (true, true, true, true));
}

#[test]
fn an_opened_image_streams_its_bytes_from_the_first_byte() {
    let (_directory, bank) = bank();
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    let (_, mut file) = bank.open_image(&added.image.hash).unwrap();
    let mut streamed = Vec::new();
    file.read_to_end(&mut streamed).unwrap();
    assert_eq!(streamed, bytes);
}
