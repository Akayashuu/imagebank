mod status;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE;
use rusqlite::{Connection, params};
use tempfile::TempDir;

use super::Catalog;
use super::write::{CLASHING_SKELETON, TAKEN_NAME};
use crate::annotation::AnnotationChange;
use crate::confusables::{casefold, skeleton_of};
use crate::entry::{NewEntry, Origin};
use crate::error::{BankError, IndexAction, Refusal};
use crate::image::ImageInfo;
use crate::listing::SearchQuery;
use crate::name::{Actor, Slug};
use crate::root::PinnedDir;

const INIT: &str = include_str!("../../migrations/0001_init.sql");

fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 8, 0, 0, 0, 8, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

fn open_in(directory: &Path, name: &str) -> Catalog {
    let root = PinnedDir::open_root(directory).unwrap();
    Catalog::open(&root, name).unwrap()
}

fn catalog() -> (TempDir, Catalog) {
    let directory = tempfile::tempdir().unwrap();
    let catalog = open_in(directory.path(), "catalog.sqlite");
    (directory, catalog)
}

fn add(catalog: &Catalog, collection: &str, name: &str) -> Result<(), BankError> {
    let image = ImageInfo::read(&png(1)).unwrap();
    let entry = NewEntry {
        project: "pets".parse::<Slug>().unwrap(),
        collection: collection.parse().unwrap(),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    };
    let actor: Actor = "owner".parse().unwrap();
    catalog.add_entry(&entry, &image, &actor).map(drop)
}

fn names_in(catalog: &Catalog, collection: &str) -> usize {
    catalog
        .entry_names(&"pets".parse().unwrap(), &collection.parse().unwrap())
        .unwrap()
        .len()
}

fn legacy_bank(path: &Path) -> Connection {
    let connection = Connection::open(path).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection
        .execute("INSERT INTO project (name, created_at) VALUES ('pets', 0)", [])
        .unwrap();
    connection
        .execute(
            "INSERT INTO collection (project_id, name, created_at) VALUES (1, 'cats', 0)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO image (hash, format, width, height, bytes, created_at) VALUES ('h', 'png', 8, 8, 1, 0)",
            [],
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    connection
}

fn insert_legacy_entry(connection: &Connection, id: i64, name: &str) {
    connection
        .execute(
            "INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at) \
             VALUES (?, 1, 'h', ?, 'uploaded', 0)",
            params![id, name],
        )
        .unwrap();
}

#[test]
fn a_bank_with_a_clash_opens_keeps_it_and_refuses_a_new_one() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let connection = legacy_bank(&path);
    insert_legacy_entry(&connection, 1, "cop");
    insert_legacy_entry(&connection, 2, "сор");
    drop(connection);

    let catalog = open_in(directory.path(), "catalog.sqlite");
    assert_eq!(names_in(&catalog, "cats"), 2);
    let refusal = add(&catalog, "cats", "Cop").unwrap_err();
    assert!(
        matches!(refusal, BankError::Confusable { ref other, .. } if other == "cop"),
        "{refusal}"
    );
    add(&catalog, "cats", "dog").unwrap();
    assert_eq!(names_in(&catalog, "cats"), 3);
}

#[test]
fn a_migrated_bank_keeps_the_rows_hanging_off_its_entries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let connection = legacy_bank(&path);
    insert_legacy_entry(&connection, 1, "cop");
    connection
        .execute("INSERT INTO tag (entry_id, tag) VALUES (1, 'cat')", [])
        .unwrap();
    connection
        .execute(
            "INSERT INTO annotation (entry_id, status, rating, updated_at) VALUES (1, 'keep', 3, 0)",
            [],
        )
        .unwrap();
    drop(connection);

    let catalog = open_in(directory.path(), "catalog.sqlite");
    assert_eq!(names_in(&catalog, "cats"), 1);
    let reader = Connection::open(&path).unwrap();
    let tags: i64 = reader
        .query_row("SELECT count(*) FROM tag WHERE entry_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    let annotations: i64 = reader
        .query_row("SELECT count(*) FROM annotation WHERE entry_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!((tags, annotations), (1, 1));
}

#[test]
fn an_entry_without_a_name_skeleton_is_refused_by_the_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    drop(open_in(directory.path(), "catalog.sqlite"));
    let connection = Connection::open(&path).unwrap();
    connection
        .execute("INSERT INTO project (name, created_at) VALUES ('pets', 0)", [])
        .unwrap();
    connection
        .execute(
            "INSERT INTO collection (project_id, name, created_at) VALUES (1, 'cats', 0)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO image (hash, format, width, height, bytes, created_at) VALUES ('h', 'png', 8, 8, 1, 0)",
            [],
        )
        .unwrap();
    let refused = connection.execute(
        "INSERT INTO entry (collection_id, image_hash, name, origin, created_at) \
         VALUES (1, 'h', 'cop', 'uploaded', 0)",
        [],
    );
    assert!(refused.is_err(), "{refused:?}");
}

#[test]
fn the_unique_index_maps_a_skeleton_clash_to_confusable_when_the_precheck_is_bypassed() {
    let (_directory, catalog) = catalog();
    add(&catalog, "cats", "cop").unwrap();
    let connection = catalog.connect().unwrap();
    let collection_id: i64 = connection
        .query_row("SELECT collection_id FROM entry WHERE name = 'cop'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let raw = connection.execute(
        "INSERT INTO entry (collection_id, image_hash, name, origin, source_path, created_at, name_skeleton) \
         SELECT collection_id, image_hash, 'сор', origin, source_path, created_at, name_skeleton \
         FROM entry WHERE name = 'cop'",
        [],
    );
    let Err(error @ rusqlite::Error::SqliteFailure(failure, _)) = raw else {
        panic!("the UNIQUE index must refuse a second row with the same skeleton: {raw:?}");
    };
    assert_eq!(failure.extended_code, SQLITE_CONSTRAINT_UNIQUE);
    let entry = NewEntry {
        project: "pets".parse().unwrap(),
        collection: "cats".parse().unwrap(),
        name: "сор".parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    };
    let key = skeleton_of("cop");
    let mapped = super::write::unique_clash(&connection, &entry, collection_id, &key, error);
    assert!(
        matches!(mapped, BankError::Confusable { ref other, .. } if other == "cop"),
        "{mapped:?}"
    );
}

#[test]
fn a_final_sigma_has_one_key_on_every_path() {
    let (_directory, catalog) = catalog();
    let spellings = ["ΟΔΟΣ", "οδος", "οδοσ"];
    for name in spellings {
        assert_eq!(skeleton_of(name), skeleton_of("ΟΔΟΣ"), "{name}");
        assert_eq!(casefold(name), "οδοσ", "{name}");
    }
    let connection = catalog.connect().unwrap();
    for name in spellings {
        let folded: String = connection
            .query_row("SELECT casefold(?)", [name], |row| row.get(0))
            .unwrap();
        assert_eq!(folded, casefold(name), "{name}");
    }
    add(&catalog, "cats", "ΟΔΟΣ").unwrap();
    for name in ["οδος", "οδοσ"] {
        assert!(
            matches!(add(&catalog, "cats", name), Err(BankError::Confusable { .. })),
            "{name}"
        );
    }
}

#[test]
fn a_bank_keyed_before_the_final_sigma_rule_is_rekeyed_on_open() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let first = open_in(directory.path(), "catalog.sqlite");
    add(&first, "cats", "ΟΔΟΣ").unwrap();
    drop(first);
    let connection = Connection::open(&path).unwrap();
    connection
        .execute("UPDATE entry SET name_skeleton = 'οδος' WHERE name = 'ΟΔΟΣ'", [])
        .unwrap();
    connection
        .execute_batch(
            "DROP INDEX annotation_status;
             ALTER TABLE entry DROP COLUMN name_casefold;
             ALTER TABLE generation DROP COLUMN prompt_casefold;
             ALTER TABLE generation DROP COLUMN negative_casefold;
             ALTER TABLE annotation DROP COLUMN note_casefold;",
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 3).unwrap();
    drop(connection);
    let reopened = open_in(directory.path(), "catalog.sqlite");
    assert!(matches!(
        add(&reopened, "cats", "οδος"),
        Err(BankError::Confusable { .. })
    ));
}

#[test]
fn both_uniqueness_lookups_are_index_searches() {
    let (_directory, catalog) = catalog();
    let connection = catalog.connect().unwrap();
    assert!(plan_of(&connection, TAKEN_NAME).contains("(collection_id=? AND name=?)"));
    assert!(plan_of(&connection, CLASHING_SKELETON).contains("(collection_id=? AND name_skeleton=?)"));
}

fn statuses_catalog() -> (TempDir, Catalog) {
    let (directory, catalog) = catalog();
    catalog
        .write(IndexAction::Add, |transaction| {
            Ok(transaction.execute_batch(
                "INSERT INTO project (id, name, created_at) VALUES (1, 'pets', 0);
                 INSERT INTO collection (id, project_id, name, created_at)
                     VALUES (1, 1, 'cats-1', 0), (2, 1, 'cats-2', 0), (3, 1, 'cats-3', 0), (4, 1, 'cats-4', 0);
                 WITH RECURSIVE numbers (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM numbers WHERE i < 20000)
                 INSERT INTO image (hash, format, width, height, bytes, created_at)
                     SELECT 'h' || i, 'png', 1, 1, 1, 0 FROM numbers;
                 WITH RECURSIVE numbers (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM numbers WHERE i < 20000)
                 INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at, name_skeleton, name_casefold)
                     SELECT i, i % 4 + 1, 'h' || i, 'cat-' || i, 'uploaded', i, 'cat-' || i, 'cat-' || i FROM numbers;
                 WITH RECURSIVE numbers (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM numbers WHERE i < 20000)
                 INSERT INTO annotation (entry_id, status, rating, note, updated_at, note_casefold)
                     SELECT i, CASE WHEN i % 500 = 0 THEN 'reject' WHEN i % 3 = 0 THEN 'keep' WHEN i % 3 = 1 THEN 'maybe' ELSE 'unreviewed' END,
                         0, '', 0, '' FROM numbers;
                 WITH RECURSIVE numbers (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM numbers WHERE i < 20000)
                 INSERT INTO generation (entry_id, generator, seed) SELECT i, 'gen-' || (i % 7), i FROM numbers;
                 ANALYZE;",
            )?)
        })
        .unwrap();
    (directory, catalog)
}

#[test]
fn a_common_status_search_reads_its_entries_in_order_without_sorting() {
    let (_directory, catalog) = statuses_catalog();
    let query = SearchQuery {
        statuses: vec!["keep".parse().unwrap()],
        ..SearchQuery::default()
    };
    let plan = catalog
        .read(IndexAction::Search, |connection| {
            super::read::search_plan(connection, &query)
        })
        .unwrap();
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
}

#[test]
fn a_rare_status_search_starts_from_its_annotations() {
    let (_directory, catalog) = statuses_catalog();
    let query = SearchQuery {
        statuses: vec!["reject".parse().unwrap()],
        ..SearchQuery::default()
    };
    let plan = catalog
        .read(IndexAction::Search, |connection| {
            super::read::search_plan(connection, &query)
        })
        .unwrap();
    let first = plan.lines().next().unwrap_or_default();
    assert!(first.contains("annotation"), "{plan}");
}

#[test]
fn a_failed_search_names_the_operation_without_the_statement() {
    let (_directory, catalog) = catalog();
    catalog
        .write(IndexAction::Add, |transaction| {
            Ok(transaction.execute_batch("DROP TABLE annotation;")?)
        })
        .unwrap();
    let message = catalog.search(&SearchQuery::default()).unwrap_err().to_string();
    assert_eq!(message, "the index failed to count");
    assert!(
        !message.contains("SELECT") && !message.contains("annotation"),
        "{message}"
    );
}

#[test]
fn a_failed_status_filter_names_the_count_operation() {
    let (_directory, catalog) = catalog();
    catalog
        .write(IndexAction::Add, |transaction| {
            Ok(transaction.execute_batch("DROP TABLE annotation;")?)
        })
        .unwrap();
    let query = SearchQuery {
        statuses: vec!["keep".parse().unwrap()],
        ..SearchQuery::default()
    };
    let message = catalog.search(&query).unwrap_err().to_string();
    assert_eq!(message, "the index failed to count");
}

#[test]
fn a_failed_write_names_its_operation() {
    let (_directory, catalog) = catalog();
    catalog
        .write(IndexAction::Add, |transaction| {
            Ok(transaction.execute_batch("DROP TABLE project;")?)
        })
        .unwrap();
    let project: Slug = "pets".parse().unwrap();
    let message = catalog.create_project(&project, "").unwrap_err().to_string();
    assert_eq!(message, "the index failed to create a project");
}

fn plan_of(connection: &Connection, sql: &str) -> String {
    let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let details: Vec<String> = statement
        .query_map(params![1, "x"], |row| row.get(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    details.join("\n")
}

#[test]
fn a_database_swapped_for_a_link_after_the_check_is_refused_and_nothing_is_written_behind_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let outside = directory.path().join("outside.sqlite");
    fs::write(&outside, b"victim").unwrap();
    let past = SystemTime::now().checked_sub(Duration::from_secs(7200)).unwrap();
    fs::File::open(&outside).unwrap().set_modified(past).unwrap();
    let modified = fs::metadata(&outside).unwrap().modified().unwrap();
    let catalog = open_in(directory.path(), "catalog.sqlite");
    let outcome = catalog.connect_between(|| {
        fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
    });
    assert!(
        matches!(
            outcome.as_ref().err(),
            Some(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(fs::read(&outside).unwrap(), b"victim");
    assert_eq!(fs::metadata(&outside).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::read_link(&path).unwrap(), outside);
}

#[test]
fn a_wal_hard_linked_to_a_file_outside_the_bank_is_refused_and_that_file_is_not_written() {
    let directory = tempfile::tempdir().unwrap();
    let outside = directory.path().join("outside.bin");
    fs::write(&outside, b"victim").unwrap();
    let modified = fs::metadata(&outside).unwrap().modified().unwrap();
    fs::hard_link(&outside, directory.path().join("catalog.sqlite-wal")).unwrap();
    let root = PinnedDir::open_root(directory.path()).unwrap();
    let outcome = Catalog::open(&root, "catalog.sqlite");
    assert!(matches!(
        outcome,
        Err(BankError::Refused {
            refusal: Refusal::Linked,
            ..
        })
    ));
    assert_eq!(fs::read(&outside).unwrap(), b"victim");
    assert_eq!(fs::metadata(&outside).unwrap().modified().unwrap(), modified);
}

#[test]
fn a_wal_planted_as_a_link_to_a_file_outside_the_bank_is_refused_and_that_file_is_not_written() {
    let directory = tempfile::tempdir().unwrap();
    let outside = directory.path().join("outside.bin");
    fs::write(&outside, b"victim").unwrap();
    let modified = fs::metadata(&outside).unwrap().modified().unwrap();
    symlink(&outside, directory.path().join("catalog.sqlite-wal")).unwrap();
    let root = PinnedDir::open_root(directory.path()).unwrap();
    let outcome = Catalog::open(&root, "catalog.sqlite");
    assert!(matches!(
        outcome,
        Err(BankError::Refused {
            refusal: Refusal::Link,
            ..
        })
    ));
    assert_eq!(fs::read(&outside).unwrap(), b"victim");
    assert_eq!(fs::metadata(&outside).unwrap().modified().unwrap(), modified);
}
