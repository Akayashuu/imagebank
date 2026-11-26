use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::{Bank, GARBAGE_BATCH_FILES, data_base};
use crate::lock::{LockAnchor, lock_exclusive_within};

fn lock_is_free(anchor: &LockAnchor) {
    lock_exclusive_within(anchor, Duration::ZERO).unwrap();
}

#[test]
fn the_sweep_frees_the_lock_before_every_batch() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    bank.between_batches = Some(lock_is_free);
    let shard = directory.path().join("data").join("blobs").join("00");
    fs::create_dir_all(&shard).unwrap();
    let past = SystemTime::now().checked_sub(Duration::from_secs(7200)).unwrap();
    for index in 0..=GARBAGE_BATCH_FILES {
        let path = shard.join(format!("{index:064x}.png"));
        fs::write(&path, b"stored").unwrap();
        fs::File::open(&path).unwrap().set_modified(past).unwrap();
    }
    let report = bank.collect_garbage().unwrap();
    assert_eq!(
        report.blobs_removed,
        u64::try_from(GARBAGE_BATCH_FILES + 1).unwrap()
    );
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
