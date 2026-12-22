use std::cell::Cell;
use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};

use super::secrets::SCRUB_CALLS;
use super::*;
use crate::annotation::MAX_TAGS_PER_CHANGE;
use crate::image::fixture::png;
use crate::{Actor, SearchQuery};

fn staged(bytes: usize) -> StagedImage {
    StagedImage {
        path: PathBuf::from("frame.png"),
        entry: ScrubbedEntry::with_generation(
            NewEntry {
                project: "pets".parse().unwrap(),
                collection: "batch".parse().unwrap(),
                name: "frame".parse().unwrap(),
                origin: Origin::Imported,
                source_path: None,
                generation: None,
                annotation: AnnotationChange::default(),
            },
            None,
        ),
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
    staged_image_annotated(name, salt, AnnotationChange::default())
}

fn staged_image_annotated(name: &str, salt: u8, annotation: AnnotationChange) -> StagedImage {
    let bytes = png(1, 1, salt);
    StagedImage {
        path: PathBuf::from(format!("{name}.png")),
        entry: ScrubbedEntry::with_generation(
            NewEntry {
                project: "pets".parse().unwrap(),
                collection: "batch".parse().unwrap(),
                name: name.parse().unwrap(),
                origin: Origin::Imported,
                source_path: None,
                generation: None,
                annotation,
            },
            None,
        ),
        image: ImageInfo::read(&bytes).unwrap(),
        bytes,
    }
}

#[test]
fn a_chunk_with_one_item_over_the_tag_cap_writes_none_of_its_rows() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let over = staged_image_annotated(
        "over",
        2,
        AnnotationChange {
            tags_add: (0..=MAX_TAGS_PER_CHANGE)
                .map(|index| format!("tag-{index}").parse().unwrap())
                .collect(),
            ..AnnotationChange::default()
        },
    );
    let chunk = [staged_image("first", 1), over, staged_image("third", 3)];
    let error = bank.add_chunk(&chunk, (&actor).into()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { .. })
    ));
    let page = bank.search(&SearchQuery::default()).unwrap();
    assert_eq!(page.total, Some(0));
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
        bank.add_chunk(&[first, second], (&actor).into()),
        Err(BankError::Refused { .. })
    ));
    assert!(!blob.exists());
}

#[test]
fn a_confusable_refused_at_the_flush_is_a_failure_with_its_reason() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    bank.add_chunk(&[staged_image("cop", 1)], (&actor).into())
        .unwrap();
    let mut chunk = Chunk::default();
    chunk.push(staged_image("сор", 2));
    let mut report = ImportReport::default();
    bank.flush_chunk(&mut chunk, (&actor).into(), &mut report)
        .unwrap();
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
    bank.add_chunk(&[staged_image("cop", 1)], (&actor).into())
        .unwrap();
    bank.blobs.refuse_removal = true;
    let mut chunk = Chunk::default();
    chunk.push(staged_image("fresh", 2));
    chunk.push(staged_image("cop", 3));
    let mut report = ImportReport::default();
    bank.flush_chunk(&mut chunk, (&actor).into(), &mut report)
        .unwrap();
    assert_eq!((report.added, report.skipped), (1, 1));
    assert_eq!(report.failures(), Vec::new());
    let leftover = staged_image("cop", 3).image.hash;
    assert_eq!(
        report.cleanup_failures,
        vec![format!("blob {leftover}: left for garbage collection")]
    );
    let page = bank.search(&SearchQuery::default()).unwrap();
    assert_eq!(page.total, Some(2));
    assert!(!report.cleanup_failures[0].contains(&*directory.path().to_string_lossy()));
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

fn scrub_calls_of_an_import_of(images: usize) -> usize {
    let work = tempfile::tempdir().unwrap();
    let batch = work.path().join("import").join("batch");
    let images_dir = batch.join("images");
    fs::create_dir_all(&images_dir).unwrap();
    for index in 0..images {
        let salt = u8::try_from(index % 256).unwrap();
        fs::write(images_dir.join(format!("photo_{index:04}.png")), png(4, 4, salt)).unwrap();
    }
    fs::write(
        batch.join("manifest.json"),
        r#"{"purpose":"pets","jobs":[{"name":"photo","description":"a cat","api_key":"sk-LEAKKEY123456789","candidates":["x"],"output":"images"}]}"#,
    )
    .unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "scrub-proj".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "scrub".parse().unwrap();
    SCRUB_CALLS.with(|count| count.set(0));
    let report = bank
        .import(&work.path().join("import"), &options, &actor)
        .unwrap();
    assert_eq!(report.added, u64::try_from(images).unwrap());
    SCRUB_CALLS.with(Cell::get)
}

#[test]
fn a_job_is_scrubbed_once_however_many_images_it_yields() {
    let few = scrub_calls_of_an_import_of(3);
    let many = scrub_calls_of_an_import_of(30);
    assert!(few > 0, "the job carries a secret to scrub");
    assert_eq!(
        many, few,
        "scrubbing repeats per image: {few} for 3 images, {many} for 30"
    );
}
