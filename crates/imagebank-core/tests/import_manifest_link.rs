//! A symlinked `manifest.json` is one failure, its batch is skipped, and that batch is not counted.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use imagebank_core::{ImportOptions, ImportReport};

mod support;

use support::{bank, owner, png, slug};

fn options() -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    }
}

#[test]
fn a_symlinked_manifest_is_one_failure_and_its_batch_is_not_counted() {
    let (directory, bank) = bank();
    let import = directory.path().join("import");
    let linked = import.join("linked");
    fs::create_dir_all(&linked).unwrap();
    fs::write(linked.join("photo.png"), png(4, 4, 21)).unwrap();
    let outside = directory.path().join("outside.json");
    fs::write(&outside, r#"{"purpose":"pets"}"#).unwrap();
    symlink(&outside, linked.join("manifest.json")).unwrap();

    let report: ImportReport = bank.import(&import, &options(), &owner()).unwrap();

    assert_eq!(report.added, 0);
    assert_eq!(report.collections, 0);
    assert_eq!(failure_paths(&report), [PathBuf::from("linked/manifest.json")]);
    assert!(
        report.failures()[0].reason.contains("the manifest is a link"),
        "{:?}",
        report.failures()
    );
}

#[test]
fn a_real_batch_next_to_a_symlinked_manifest_is_counted_once() {
    let (directory, bank) = bank();
    let import = directory.path().join("import");
    let linked = import.join("linked");
    let real = import.join("real");
    fs::create_dir_all(&linked).unwrap();
    fs::create_dir_all(&real).unwrap();
    fs::write(linked.join("photo.png"), png(4, 4, 22)).unwrap();
    fs::write(real.join("photo.png"), png(4, 4, 23)).unwrap();
    let outside = directory.path().join("outside.json");
    fs::write(&outside, r#"{"purpose":"pets"}"#).unwrap();
    symlink(&outside, linked.join("manifest.json")).unwrap();

    let report = bank.import(&import, &options(), &owner()).unwrap();

    assert_eq!(report.added, 1);
    assert_eq!(report.collections, 1);
}

fn failure_paths(report: &ImportReport) -> Vec<PathBuf> {
    report
        .failures()
        .iter()
        .map(|failure| failure.path.clone())
        .collect()
}
