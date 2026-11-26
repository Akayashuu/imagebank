use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use tempfile::TempDir;

use super::Catalog;
use crate::annotation::AnnotationChange;
use crate::entry::{NewEntry, Origin};
use crate::error::BankError;
use crate::image::ImageInfo;
use crate::name::{Actor, Slug};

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

fn catalog() -> (TempDir, Catalog) {
    let directory = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(&directory.path().join("catalog.sqlite")).unwrap();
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

#[test]
fn a_bank_with_a_clash_opens_keeps_it_and_refuses_a_new_one() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let connection = Connection::open(&path).unwrap();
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
    for (id, name) in [(1, "cop"), (2, "сор")] {
        connection
            .execute(
                "INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at) \
                 VALUES (?, 1, 'h', ?, 'uploaded', 0)",
                params![id, name],
            )
            .unwrap();
    }
    connection.pragma_update(None, "user_version", 1).unwrap();
    drop(connection);

    let catalog = Catalog::open(&path).unwrap();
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
fn adds_into_a_crowded_collection_stay_near_the_empty_one() {
    let (_directory, catalog) = catalog();
    let empty = timed_adds(&catalog, "empty", "fresh");
    for index in 0..10_000 {
        add(&catalog, "crowded", &format!("item-{index:05}")).unwrap();
    }
    let crowded = timed_adds(&catalog, "crowded", "late");
    assert!(
        crowded <= empty * 3 + Duration::from_millis(200),
        "empty {empty:?}, crowded {crowded:?}"
    );
}

fn timed_adds(catalog: &Catalog, collection: &str, prefix: &str) -> Duration {
    let started = Instant::now();
    for index in 0..2_000 {
        add(catalog, collection, &format!("{prefix}-{index:05}")).unwrap();
    }
    started.elapsed()
}
