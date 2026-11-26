//! The index and the lock file stay private, even under a data directory that others can read.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use imagebank_core::{Bank, BankError, Refusal};
use tempfile::TempDir;

#[cfg(test)]
fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_index_and_the_lock_are_private_under_a_wider_existing_root() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    let _bank = Bank::open(root.clone()).unwrap();
    assert_eq!(mode(&root.join("imagebank.db")), 0o600);
    assert_eq!(mode(&root.join("gc.lock")), 0o600);
    for sidecar in ["imagebank.db-wal", "imagebank.db-shm"] {
        let path = root.join(sidecar);
        if path.exists() {
            assert_eq!(mode(&path), 0o600, "{sidecar}");
        }
    }
}

#[test]
fn a_wider_index_and_lock_left_by_an_older_version_are_tightened() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    fs::create_dir(&root).unwrap();
    for name in ["imagebank.db", "gc.lock"] {
        fs::write(root.join(name), b"").unwrap();
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o644)).unwrap();
    }
    let _bank = Bank::open(root.clone()).unwrap();
    assert_eq!(mode(&root.join("imagebank.db")), 0o600);
    assert_eq!(mode(&root.join("gc.lock")), 0o600);
}

#[test]
fn a_symlinked_lock_file_is_refused_and_its_target_is_left_alone() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    fs::create_dir(&root).unwrap();
    let target = directory.path().join("outside.lock");
    fs::write(&target, b"outside").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, root.join("gc.lock")).unwrap();
    assert!(matches!(
        Bank::open(root),
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert_eq!(mode(&target), 0o644);
    assert_eq!(fs::read(&target).unwrap(), b"outside");
}

#[test]
fn a_symlinked_index_is_refused_and_its_target_is_left_alone() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    fs::create_dir(&root).unwrap();
    let target = directory.path().join("outside.db");
    fs::write(&target, b"outside").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, root.join("imagebank.db")).unwrap();
    assert!(matches!(
        Bank::open(root),
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert_eq!(mode(&target), 0o644);
    assert_eq!(fs::read(&target).unwrap(), b"outside");
}

#[test]
fn a_symlinked_index_sidecar_is_refused_and_its_target_is_left_alone() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    drop(Bank::open(root.clone()).unwrap());
    let target = directory.path().join("outside.wal");
    fs::write(&target, b"outside").unwrap();
    let sidecar = root.join("imagebank.db-wal");
    if sidecar.exists() {
        fs::remove_file(&sidecar).unwrap();
    }
    symlink(&target, sidecar).unwrap();
    assert!(matches!(
        Bank::open(root),
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert_eq!(fs::read(&target).unwrap(), b"outside");
}

#[test]
fn a_symlinked_root_is_refused_and_nothing_is_created_behind_it() {
    let directory = TempDir::new().unwrap();
    let real = directory.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = directory.path().join("data");
    symlink(&real, &link).unwrap();
    assert!(matches!(
        Bank::open(link),
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert!(fs::read_dir(&real).unwrap().next().is_none());
}
