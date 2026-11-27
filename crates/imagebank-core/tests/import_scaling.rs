//! Growth of a dry-run import with the number of top-level batch folders.

mod support;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use imagebank_core::ImportOptions;

use support::{bank, owner, png, slug};

const SMALL: usize = 500;
const LARGE: usize = 8_000;
const MAX_GROWTH: f64 = 40.0;
const REPS: usize = 3;

#[cfg(test)]
fn write_folders(root: &Path, count: usize) {
    let bytes = png(1, 1, 1);
    for index in 0..count {
        let folder = root.join(format!("batch-{index:05}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("image.png"), &bytes).unwrap();
    }
}

#[cfg(test)]
fn fastest_dry_run(count: usize) -> Duration {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_folders(&incoming, count);
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: true,
    };
    let owner = owner();
    (0..REPS)
        .map(|_| {
            let started = Instant::now();
            let report = bank.import(&incoming, &options, &owner).unwrap();
            let elapsed = started.elapsed();
            assert_eq!(report.collections, u64::try_from(count).unwrap());
            elapsed
        })
        .min()
        .unwrap()
}

#[test]
fn a_dry_run_grows_linearly_with_the_number_of_batch_folders() {
    let small = fastest_dry_run(SMALL).as_secs_f64();
    let large = fastest_dry_run(LARGE).as_secs_f64();
    let growth = large / small.max(f64::MIN_POSITIVE);
    assert!(
        growth < MAX_GROWTH,
        "{LARGE} folders took {growth:.1} times as long as {SMALL}, a linear walk stays near 16"
    );
}
