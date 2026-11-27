//! Reads of user-named files stay bounded: a device, a pipe or an oversized file is refused, never read whole.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use imagebank_core::{Actor, Bank, BankError, ImportOptions, InvalidInput, MAX_IMAGE_BYTES, Slug};
use tempfile::TempDir;

#[cfg(test)]
fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}

#[cfg(test)]
fn import_options() -> ImportOptions {
    ImportOptions {
        project: "enderbot".parse::<Slug>().unwrap(),
        generator: "pixellab".parse::<Slug>().unwrap(),
        dry_run: false,
    }
}

#[cfg(test)]
fn make_fifo(path: &Path) {
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

#[cfg(test)]
fn sparse_file(path: &Path, length: u64) {
    fs::File::create(path).unwrap().set_len(length).unwrap();
}

#[test]
fn a_device_is_refused_before_it_is_read() {
    assert!(matches!(
        Bank::read_image_file(Path::new("/dev/zero")),
        Err(BankError::Input(InvalidInput::NotARegularFile { .. }))
    ));
}

#[test]
fn a_pipe_is_refused_without_waiting_for_a_writer() {
    let directory = tempfile::tempdir().unwrap();
    let pipe = directory.path().join("pipe.png");
    make_fifo(&pipe);
    assert!(matches!(
        Bank::read_image_file(&pipe),
        Err(BankError::Input(InvalidInput::NotARegularFile { .. }))
    ));
}

#[test]
fn an_image_file_over_the_limit_is_refused_with_the_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("huge.png");
    let limit = u64::try_from(MAX_IMAGE_BYTES).unwrap();
    sparse_file(&path, limit.saturating_add(1));
    assert!(matches!(
        Bank::read_image_file(&path),
        Err(BankError::Input(InvalidInput::FileTooLarge { limit: found, .. })) if found == limit
    ));
}

#[test]
fn a_manifest_that_is_a_pipe_fails_its_batch_without_waiting() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pipe-batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("hero.png"), b"read only after the manifest").unwrap();
    make_fifo(&batch.join("manifest.json"));
    let report = bank
        .import(&incoming, &import_options(), &"owner".parse::<Actor>().unwrap())
        .unwrap();
    assert_eq!((report.added, report.failures().len()), (0, 1));
    assert!(report.failures().first().unwrap().path.ends_with("manifest.json"));
}

#[test]
fn a_manifest_over_its_byte_cap_fails_its_batch() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("huge-batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("hero.png"), b"read only after the manifest").unwrap();
    sparse_file(&batch.join("manifest.json"), 16 * 1024 * 1024 + 1);
    let report = bank
        .import(&incoming, &import_options(), &"owner".parse::<Actor>().unwrap())
        .unwrap();
    assert_eq!((report.added, report.failures().len()), (0, 1));
    assert!(report.failures().first().unwrap().reason.contains("byte limit"));
}

#[test]
fn a_symlink_to_an_image_is_refused_at_read_time() {
    let directory = tempfile::tempdir().unwrap();
    let outside = directory.path().join("outside.png");
    fs::write(&outside, b"not really an image, but a regular file").unwrap();
    let link = directory.path().join("linked.png");
    symlink(&outside, &link).unwrap();
    assert!(matches!(
        Bank::read_image_file(&link),
        Err(BankError::Input(InvalidInput::NotARegularFile { .. }))
    ));
}
