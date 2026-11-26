//! The index and the lock file stay private, even under a data directory that others can read.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use imagebank_core::Bank;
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
