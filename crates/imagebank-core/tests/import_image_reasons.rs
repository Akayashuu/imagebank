//! An image the import refuses gets a reason that never names the file.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use imagebank_core::{ImportOptions, ImportReport};

mod support;

use support::{bank, owner, png, slug};

const ONE_BYTE_OVER_THE_LIMIT: u64 = 32 * 1024 * 1024 + 1;

#[cfg(test)]
fn options(dry_run: bool) -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run,
    }
}

#[cfg(test)]
fn reason_for<'report>(report: &'report ImportReport, file: &str) -> &'report str {
    let failure = report
        .failures()
        .iter()
        .find(|failure| failure.path.ends_with(file))
        .expect("the refused image is listed in the failures");
    failure.reason.as_str()
}

#[cfg(test)]
fn assert_reasons_name_no_file(work: &Path, file: &str, marker: &str) {
    let (_directory, bank) = bank();
    for dry_run in [true, false] {
        let report = bank
            .import(&work.join("import"), &options(dry_run), &owner())
            .unwrap();
        let reason = reason_for(&report, file);
        assert!(!reason.contains(marker), "dry run {dry_run}: {reason}");
        assert!(
            !reason.contains(&work.display().to_string()),
            "dry run {dry_run}: {reason}"
        );
    }
}

#[test]
fn an_image_over_the_size_limit_is_refused_without_its_name_in_the_reason() {
    let work = tempfile::tempdir().unwrap();
    let batch = work.path().join("import").join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("good.png"), png(4, 4, 1)).unwrap();
    fs::File::create(batch.join("bigmarker.png"))
        .unwrap()
        .set_len(ONE_BYTE_OVER_THE_LIMIT)
        .unwrap();
    assert_reasons_name_no_file(work.path(), "bigmarker.png", "bigmarker");
}

#[test]
fn an_image_that_cannot_be_read_is_refused_without_its_name_in_the_reason() {
    let work = tempfile::tempdir().unwrap();
    let batch = work.path().join("import").join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("good.png"), png(4, 4, 2)).unwrap();
    let locked = batch.join("lockedmarker.png");
    fs::write(&locked, b"lockedmarker is not an image").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    assert_reasons_name_no_file(work.path(), "lockedmarker.png", "lockedmarker");
}
