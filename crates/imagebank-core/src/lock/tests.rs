use std::fs;
use std::time::Duration;

use tempfile::TempDir;

use super::{GC_LOCK_FILE, LockAnchor, lock_exclusive_within};
use crate::error::{BankError, Refusal};

#[test]
fn a_second_anchor_after_a_rename_cannot_take_the_lock() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    let first = LockAnchor::pin(root).unwrap();
    let held = lock_exclusive_within(&first, Duration::ZERO).unwrap();
    fs::rename(root.join(GC_LOCK_FILE), root.join("moved.lock")).unwrap();
    fs::write(root.join(GC_LOCK_FILE), b"").unwrap();
    let second_lock = LockAnchor::pin(root).and_then(|second| lock_exclusive_within(&second, Duration::ZERO));
    assert!(matches!(
        second_lock,
        Err(BankError::Refused {
            refusal: Refusal::Replaced,
            ..
        })
    ));
    drop(held);
}
