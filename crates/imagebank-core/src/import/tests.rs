use std::fs;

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
        Err(BankError::Io { .. })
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
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].path, PathBuf::from("сор.png"));
    assert_eq!(
        report.failures[0].reason,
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
    assert_eq!(report.failures, Vec::new());
    let leftover = staged_image("cop", 3).image.hash;
    assert_eq!(
        report.cleanup_failures,
        vec![format!("blob {leftover}: left for garbage collection")]
    );
    let page = bank.search(&SearchQuery::default()).unwrap();
    assert_eq!(page.total, 2);
    assert!(!report.cleanup_failures[0].contains(&*directory.path().to_string_lossy()));
}
