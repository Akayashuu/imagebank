use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use tempfile::TempDir;

use super::{LockAnchor, lock_exclusive_within};
use crate::error::BankError;
use crate::root::PinnedDir;

const PROBE_ROOT: &str = "IMAGEBANK_LOCK_PROBE_ROOT";
const LEGACY_LOCK_NAME: &str = "gc.lock";

fn swap_the_legacy_lock_name(root: &Path) {
    fs::write(root.join(LEGACY_LOCK_NAME), b"").unwrap();
    fs::rename(root.join(LEGACY_LOCK_NAME), root.join("moved.lock")).unwrap();
    fs::write(root.join(LEGACY_LOCK_NAME), b"").unwrap();
}

#[test]
fn a_second_anchor_after_a_name_swap_still_waits_for_the_first() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    let first = LockAnchor::pin(&PinnedDir::open_root(root).unwrap()).unwrap();
    let held = lock_exclusive_within(&first, Duration::ZERO).unwrap();
    swap_the_legacy_lock_name(root);
    let second_lock = LockAnchor::pin(&PinnedDir::open_root(root).unwrap())
        .and_then(|second| lock_exclusive_within(&second, Duration::ZERO));
    assert!(matches!(second_lock, Err(BankError::Held { .. })));
    drop(held);
}

#[test]
fn a_second_process_cannot_take_the_lock_after_a_name_swap() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    let first = LockAnchor::pin(&PinnedDir::open_root(root).unwrap()).unwrap();
    let held = lock_exclusive_within(&first, Duration::ZERO).unwrap();
    swap_the_legacy_lock_name(root);
    let probe = Command::new(env::current_exe().unwrap())
        .args(["--exact", "lock::tests::probe_child", "--nocapture"])
        .env(PROBE_ROOT, root)
        .output()
        .unwrap();
    drop(held);
    let report = String::from_utf8_lossy(&probe.stdout);
    let stderr = String::from_utf8_lossy(&probe.stderr);
    let status = probe.status;
    assert!(
        report.contains("PROBE held"),
        "child status {status}, stdout: {report}, stderr: {stderr}"
    );
}

#[test]
fn probe_child() {
    let Some(root) = env::var_os(PROBE_ROOT) else {
        return;
    };
    let outcome = PinnedDir::open_root(Path::new(&root)).and_then(|directory| {
        LockAnchor::pin(&directory)
            .and_then(|anchor| lock_exclusive_within(&anchor, Duration::ZERO).map(drop))
    });
    let word = match outcome {
        Ok(()) => "acquired",
        Err(BankError::Held { .. }) => "held",
        Err(_) => "refused",
    };
    writeln!(io::stdout().lock(), "PROBE {word}").unwrap();
}
