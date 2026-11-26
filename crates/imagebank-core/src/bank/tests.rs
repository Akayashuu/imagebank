use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::{Bank, GARBAGE_BATCH_FILES, data_base};
use crate::annotation::AnnotationChange;
use crate::entry::{NewEntry, Origin};
use crate::image::{ImageFormat, ImageHash, fixture};
use crate::lock::lock_exclusive_within;
use crate::name::{Actor, Slug};

fn lock_is_free(bank: &Bank) {
    lock_exclusive_within(&bank.anchor, Duration::ZERO).unwrap();
}

fn age(path: &Path) {
    let past = SystemTime::now().checked_sub(Duration::from_secs(7200)).unwrap();
    fs::File::open(path).unwrap().set_modified(past).unwrap();
}

fn old_file(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    age(path);
}

#[test]
fn the_sweep_frees_the_lock_before_every_batch() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    bank.between_batches = Some(lock_is_free);
    let shard = directory.path().join("data").join("blobs").join("00");
    for index in 0..=GARBAGE_BATCH_FILES {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let report = bank.collect_garbage().unwrap();
    assert_eq!(
        report.blobs_removed,
        u64::try_from(GARBAGE_BATCH_FILES + 1).unwrap()
    );
}

fn add_before_its_batch(bank: &Bank) {
    let bytes = fixture::png(8, 8, 3);
    let hash = ImageHash::of(&bytes);
    if bank.catalog.image_stored(&hash).unwrap() {
        return;
    }
    let entry = NewEntry {
        project: "enderbot".parse::<Slug>().unwrap(),
        collection: "pets".parse::<Slug>().unwrap(),
        name: "late".parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    };
    bank.add(bytes, &entry, &"owner".parse::<Actor>().unwrap())
        .unwrap();
    age(&bank.blobs.path(&hash, ImageFormat::Png));
}

#[test]
fn a_blob_referenced_after_the_walk_and_before_its_batch_is_kept() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    bank.between_batches = Some(add_before_its_batch);
    let bytes = fixture::png(8, 8, 3);
    let protected = bank.blobs.path(&ImageHash::of(&bytes), ImageFormat::Png);
    old_file(&protected, &bytes);
    let shard = directory.path().join("data").join("blobs").join("00");
    for index in 0..GARBAGE_BATCH_FILES {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let report = bank.collect_garbage().unwrap();
    assert_eq!(report.blobs_removed, u64::try_from(GARBAGE_BATCH_FILES).unwrap());
    assert!(protected.exists());
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}

#[test]
fn an_absolute_home_gives_the_local_share_folder() {
    assert_eq!(
        data_base(None, Some(os("/home/someone"))),
        Some(PathBuf::from("/home/someone/.local/share"))
    );
}

#[test]
fn a_relative_home_gives_no_data_folder() {
    assert_eq!(data_base(None, Some(os("relative/home"))), None);
}

#[test]
fn an_absolute_xdg_data_home_wins_over_home() {
    assert_eq!(
        data_base(Some(os("/srv/data")), Some(os("/home/someone"))),
        Some(PathBuf::from("/srv/data"))
    );
}

#[test]
fn a_relative_xdg_data_home_falls_back_to_an_absolute_home() {
    assert_eq!(
        data_base(Some(os("relative/data")), Some(os("/home/someone"))),
        Some(PathBuf::from("/home/someone/.local/share"))
    );
}
