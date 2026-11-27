use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};

use rustix::fs::{Mode, OFlags, mkdirat, open, openat};

use crate::error::Refusal;

use super::*;
use crate::SearchQuery;
use crate::annotation::MAX_TAGS_PER_CHANGE;
use crate::image::fixture::png;

fn staged(bytes: usize) -> StagedImage {
    StagedImage {
        path: PathBuf::from("frame.png"),
        entry: NewEntry {
            project: "pets".parse().unwrap(),
            collection: "batch".parse().unwrap(),
            name: "frame".parse().unwrap(),
            origin: Origin::Imported,
            source_path: None,
            generation: None,
            annotation: AnnotationChange::default(),
        },
        image: ImageInfo::read(&png(1, 1, 0)).unwrap(),
        bytes: vec![0; bytes],
    }
}

#[test]
fn a_chunk_closes_once_it_reaches_the_byte_cap() {
    let mut chunk = Chunk::default();
    chunk.push(staged(IMPORT_CHUNK_BYTES - 1));
    assert!(!chunk.is_full());
    chunk.push(staged(1));
    assert!(chunk.is_full());
}

#[test]
fn a_chunk_closes_after_the_file_that_crosses_the_byte_cap() {
    let mut chunk = Chunk::default();
    chunk.push(staged(IMPORT_CHUNK_BYTES - 1));
    chunk.push(staged(1024));
    assert!(chunk.is_full());
}

#[test]
fn a_chunk_closes_once_it_reaches_the_image_cap() {
    let mut chunk = Chunk::default();
    (1..IMPORT_CHUNK).for_each(|_| chunk.push(staged(1)));
    assert!(!chunk.is_full());
    chunk.push(staged(1));
    assert!(chunk.is_full());
}

#[test]
fn taking_a_chunk_starts_the_byte_count_over() {
    let mut chunk = Chunk::default();
    chunk.push(staged(IMPORT_CHUNK_BYTES - 1));
    assert_eq!(chunk.take().len(), 1);
    chunk.push(staged(1));
    assert!(!chunk.is_full());
}

fn staged_image(name: &str, salt: u8) -> StagedImage {
    let bytes = png(1, 1, salt);
    StagedImage {
        path: PathBuf::from(format!("{name}.png")),
        entry: NewEntry {
            project: "pets".parse().unwrap(),
            collection: "batch".parse().unwrap(),
            name: name.parse().unwrap(),
            origin: Origin::Imported,
            source_path: None,
            generation: None,
            annotation: AnnotationChange::default(),
        },
        image: ImageInfo::read(&bytes).unwrap(),
        bytes,
    }
}

#[test]
fn a_chunk_with_one_item_over_the_tag_cap_writes_none_of_its_rows() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let mut over = staged_image("over", 2);
    over.entry.annotation.tags_add = (0..=MAX_TAGS_PER_CHANGE)
        .map(|index| format!("tag-{index}").parse().unwrap())
        .collect();
    let chunk = [staged_image("first", 1), over, staged_image("third", 3)];
    let error = bank.add_chunk(&chunk, &actor).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { .. })
    ));
    let page = bank.search(&SearchQuery::default()).unwrap();
    assert_eq!(page.total, 0);
}

#[test]
fn a_lookup_overflow_fails_only_its_image() {
    let failure = link_failure(
        PathBuf::from("batch/frame.png"),
        &IndexOverflow::Dangling { value: 3 },
    );
    assert_eq!(failure.path, PathBuf::from("batch/frame.png"));
    assert_eq!(
        failure.reason,
        "the index entry points at the reference 3, which the reference table does not hold"
    );
}

#[test]
fn a_chunk_that_fails_after_writing_one_blob_leaves_none_behind() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let bank = Bank::open(&data).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let first = staged_image("first", 1);
    let second = staged_image("second", 2);
    assert_ne!(first.image.hash.shard(), second.image.hash.shard());
    let blobs = data.join("blobs");
    fs::write(blobs.join(second.image.hash.shard()), b"").unwrap();
    let blob = blobs.join(first.image.hash.shard()).join(format!(
        "{}.{}",
        first.image.hash,
        first.image.format.extension()
    ));
    assert!(matches!(
        bank.add_chunk(&[first, second], &actor),
        Err(BankError::Refused { .. })
    ));
    assert!(!blob.exists());
}

#[test]
fn a_confusable_refused_at_the_flush_is_a_failure_with_its_reason() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    bank.add_chunk(&[staged_image("cop", 1)], &actor).unwrap();
    let mut chunk = Chunk::default();
    chunk.push(staged_image("сор", 2));
    let mut report = ImportReport::default();
    bank.flush_chunk(&mut chunk, &actor, &mut report).unwrap();
    assert_eq!((report.added, report.skipped), (0, 0));
    assert_eq!(report.failures().len(), 1);
    assert_eq!(report.failures()[0].path, PathBuf::from("сор.png"));
    assert_eq!(
        report.failures()[0].reason,
        "the name reads like another name in the collection"
    );
}

#[test]
fn a_cleanup_failure_after_the_rows_are_stored_keeps_them_stored() {
    let directory = tempfile::tempdir().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    bank.add_chunk(&[staged_image("cop", 1)], &actor).unwrap();
    bank.blobs.refuse_removal = true;
    let mut chunk = Chunk::default();
    chunk.push(staged_image("fresh", 2));
    chunk.push(staged_image("cop", 3));
    let mut report = ImportReport::default();
    bank.flush_chunk(&mut chunk, &actor, &mut report).unwrap();
    assert_eq!((report.added, report.skipped), (1, 1));
    assert_eq!(report.failures(), Vec::new());
    let leftover = staged_image("cop", 3).image.hash;
    assert_eq!(
        report.cleanup_failures,
        vec![format!("blob {leftover}: left for garbage collection")]
    );
    let page = bank.search(&SearchQuery::default()).unwrap();
    assert_eq!(page.total, 2);
    assert!(!report.cleanup_failures[0].contains(&*directory.path().to_string_lossy()));
}

#[test]
fn a_folder_swapped_for_a_link_after_admission_is_refused_and_nothing_behind_it_is_imported() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let sub = admitted.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("frame.png"), png(1, 1, 1)).unwrap();
    let root = HeldRoot::open(&admitted).unwrap();
    let outside = directory.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("frame.png"), png(2, 2, 2)).unwrap();
    fs::remove_dir_all(&sub).unwrap();
    symlink(&outside, &sub).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import_held(&root, Path::new("sub"), &options, &actor);
    assert!(
        matches!(
            outcome,
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, 0);
}

#[test]
fn a_ten_thousand_level_tree_is_refused_past_the_depth_cap_and_the_scan_survives() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    fs::create_dir(&admitted).unwrap();
    let folder_flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
    let mut folder = open(&admitted, folder_flags, Mode::empty()).unwrap();
    for _ in 0..10_000 {
        mkdirat(&folder, "d", Mode::from_raw_mode(0o700)).unwrap();
        folder = openat(&folder, "d", folder_flags, Mode::empty()).unwrap();
    }
    let frame = openat(
        &folder,
        "frame.png",
        OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .unwrap();
    File::from(frame).write_all(&png(1, 1, 1)).unwrap();
    drop(folder);
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let report = bank.import(&admitted, &options, &actor).unwrap();
    assert_eq!(report.added, 0);
    assert!(
        report
            .failures()
            .iter()
            .any(|failure| failure.reason.contains("levels deep"))
    );
}

#[test]
fn a_batch_whose_manifest_is_a_link_is_named_as_a_failure_and_nothing_in_it_is_imported() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    fs::create_dir_all(&shoot).unwrap();
    fs::write(shoot.join("frame.png"), png(1, 1, 1)).unwrap();
    let outside = directory.path().join("outside.json");
    fs::write(&outside, b"{}").unwrap();
    symlink(&outside, shoot.join("manifest.json")).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let report = bank.import(&admitted, &options, &actor).unwrap();
    assert_eq!(report.added, 0);
    assert!(
        report
            .failures()
            .iter()
            .any(|failure| failure.path.ends_with("manifest.json") && failure.reason.contains("not imported")),
        "{:?}",
        report.failures()
    );
}

#[test]
fn an_unreadable_subfolder_is_a_named_failure_with_its_relative_path_and_error_kind() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    let locked = admitted.join("locked");
    fs::create_dir_all(&shoot).unwrap();
    fs::create_dir_all(&locked).unwrap();
    fs::write(shoot.join("frame.png"), png(1, 1, 1)).unwrap();
    fs::write(locked.join("frame.png"), png(2, 2, 2)).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import(&admitted, &options, &actor);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    let report = outcome.unwrap();
    assert_eq!(report.added, 1);
    let failure = report
        .failures()
        .iter()
        .find(|failure| failure.path == Path::new("locked"))
        .unwrap_or_else(|| panic!("{:?}", report.failures()));
    assert_eq!(failure.reason, "cannot read this folder: permission denied");
}

#[test]
fn an_unreadable_file_in_a_batch_is_one_named_failure_and_the_rest_imports() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    fs::create_dir_all(&shoot).unwrap();
    fs::write(shoot.join("frame_a.png"), png(1, 1, 1)).unwrap();
    fs::write(shoot.join("frame_b.png"), png(2, 2, 2)).unwrap();
    fs::write(shoot.join("frame_c.png"), png(3, 3, 3)).unwrap();
    let locked = shoot.join("frame_c.png");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import(&admitted, &options, &actor);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    let report = outcome.unwrap();
    assert_eq!(report.added, 2, "{report:?}");
    assert_eq!(report.failures().len(), 1, "{:?}", report.failures());
    let failure = &report.failures()[0];
    assert_eq!(failure.path, Path::new("shoot/frame_c.png"));
    assert_eq!(failure.reason, "cannot read this file");
}

#[test]
fn an_oversize_manifest_is_reported_by_its_path_relative_to_the_import_root() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let root = directory.path().join("batch");
    fs::create_dir(&root).unwrap();
    File::create(root.join(MANIFEST_FILE))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: true,
    };
    let actor: Actor = "owner".parse().unwrap();
    let report = bank.import(&root, &options, &actor).unwrap();
    assert_eq!(report.failures().len(), 1);
    assert_eq!(report.failures()[0].path, PathBuf::from("manifest.json"));
    assert_eq!(
        report.failures()[0].reason,
        "the file is larger than the 16777216 byte limit"
    );
    assert!(
        !report.failures()[0]
            .reason
            .contains(&*directory.path().to_string_lossy())
    );
}

#[test]
fn a_flood_of_refused_files_lists_the_first_1000_and_counts_the_rest() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let root = directory.path().join("import");
    let batch = root.join("batch");
    fs::create_dir_all(&batch).unwrap();
    for index in 0..1100 {
        fs::write(batch.join(format!("bad{index}.png")), b"not an image").unwrap();
    }
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: true,
    };
    let actor: Actor = "owner".parse().unwrap();
    let report = bank.import(&root, &options, &actor).unwrap();
    assert_eq!(report.failures().len(), 1000);
    assert_eq!(report.failures_omitted, 100);
}

fn unreadable_flood_report(dry_run: bool) -> ImportReport {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let root = directory.path().join("import");
    let batch = root.join("batch");
    fs::create_dir_all(&batch).unwrap();
    for index in 0..10_000 {
        let path = batch.join(format!("locked{index}.png"));
        fs::write(&path, png(1, 1, 1)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    }
    assert!(
        File::open(batch.join("locked0.png")).is_err(),
        "the file is still readable after chmod 000: a privileged uid bypasses the mode, so this probe cannot run as root"
    );
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run,
    };
    let actor: Actor = "owner".parse().unwrap();
    bank.import(&root, &options, &actor).unwrap()
}

#[cfg(unix)]
#[test]
fn an_unreadable_flood_in_a_dry_run_lists_the_first_1000_and_counts_the_rest() {
    let report = unreadable_flood_report(true);
    assert_eq!(report.failures().len(), 1000);
    assert_eq!(report.failures_omitted, 9000);
}

#[cfg(unix)]
#[test]
fn an_unreadable_flood_in_an_import_lists_the_first_1000_and_counts_the_rest() {
    let report = unreadable_flood_report(false);
    assert_eq!(report.failures().len(), 1000);
    assert_eq!(report.failures_omitted, 9000);
}

#[cfg(unix)]
#[test]
fn a_root_that_is_a_link_is_named_as_typed_not_by_its_target() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let target = directory.path().join("hostname.txt");
    fs::write(&target, b"x").unwrap();
    let link = directory.path().join("host");
    symlink(&target, &link).unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: true,
    };
    let actor: Actor = "owner".parse().unwrap();
    let error = bank.import(&link, &options, &actor).unwrap_err();
    assert_eq!(error.to_string(), "cannot list host");
}

#[test]
fn an_import_reads_the_resolved_folder_and_names_the_typed_one() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let resolved = directory.path().join("batch");
    fs::create_dir(&resolved).unwrap();
    File::create(resolved.join(MANIFEST_FILE))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: true,
    };
    let actor: Actor = "owner".parse().unwrap();
    let report = bank.import(&resolved, &options, &actor).unwrap();
    assert_eq!(report.failures().len(), 1);
    assert_eq!(report.failures()[0].path, PathBuf::from("manifest.json"));
}
