//! The bank's use cases, end to end against a real directory.

use std::fs;
use std::path::Path;

use imagebank_core::{
    Actor, AnnotationChange, Bank, BankError, Generation, ImportOptions, JournalField, Missing, NewEntry,
    Origin, Rating, SearchQuery, Slug, Status,
};
use tempfile::TempDir;

#[cfg(test)]
fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
fn slug(text: &str) -> Slug {
    text.parse().unwrap()
}

#[cfg(test)]
fn owner() -> Actor {
    "owner".parse().unwrap()
}

#[cfg(test)]
fn new_entry(name: &str) -> NewEntry {
    NewEntry {
        project: slug("enderbot"),
        collection: slug("pets"),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: Some(Generation {
            prompt: Some(format!("a purple {name}")),
            seed: Some(7),
            ..Generation::by(slug("pixellab"))
        }),
        annotation: AnnotationChange::default(),
    }
}

#[cfg(test)]
fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}

#[test]
fn an_added_image_comes_back_with_its_bytes_and_story() {
    let (_directory, bank) = bank();
    let bytes = png(32, 32, 1);
    let added = bank.add(&bytes, &new_entry("octopus"), &owner()).unwrap();
    let fetched = bank.get(added.id).unwrap();
    assert_eq!(fetched, added);
    assert_eq!((fetched.image.width, fetched.image.height), (32, 32));
    assert_eq!(bank.image(&added.image.hash).unwrap().1, bytes);
    let history = bank.history(added.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history.first().unwrap().field, JournalField::Added);
}

#[test]
fn a_taken_name_is_a_conflict_but_the_same_bytes_are_stored_once() {
    let (_directory, bank) = bank();
    let bytes = png(16, 16, 2);
    bank.add(&bytes, &new_entry("dice"), &owner()).unwrap();
    let again = bank.add(&bytes, &new_entry("dice"), &owner()).unwrap_err();
    assert!(matches!(again, BankError::Conflict { .. }));
    let copy = bank.add(&bytes, &new_entry("dice-copy"), &owner()).unwrap();
    assert_eq!(bank.collect_garbage().unwrap().blobs_removed, 0);
    assert_eq!(copy.image.bytes, u64::try_from(bytes.len()).unwrap());
}

#[test]
fn search_filters_on_annotation_generation_and_text() {
    let (_directory, bank) = bank();
    let kept = bank.add(&png(8, 8, 3), &new_entry("cat"), &owner()).unwrap();
    bank.add(&png(8, 8, 4), &new_entry("dog"), &owner()).unwrap();
    let change = AnnotationChange {
        status: Some(Status::Keep),
        rating: Some(Rating::try_from(4).unwrap()),
        tags_add: vec![slug("hero")],
        ..AnnotationChange::default()
    };
    bank.annotate(kept.id, &change, &owner()).unwrap();
    let query = SearchQuery {
        statuses: vec![Status::Keep],
        tags: vec![slug("hero")],
        min_rating: Some(Rating::try_from(3).unwrap()),
        ..SearchQuery::default()
    };
    let page = bank.search(&query).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.entries.first().unwrap().id, kept.id);
    let by_text = SearchQuery {
        text: Some("purple dog".to_owned()),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&by_text).unwrap().total, 1);
    let by_seed = SearchQuery {
        seed: Some(7),
        generator: Some(slug("pixellab")),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&by_seed).unwrap().total, 2);
    let fields: Vec<JournalField> = bank
        .history(kept.id)
        .unwrap()
        .iter()
        .map(|row| row.field)
        .collect();
    assert_eq!(
        fields,
        [
            JournalField::Added,
            JournalField::Status,
            JournalField::Rating,
            JournalField::Tag
        ]
    );
}

#[test]
fn a_collection_filter_needs_its_project_and_a_missing_entry_is_named() {
    let (_directory, bank) = bank();
    let lonely = SearchQuery {
        collection: Some(slug("pets")),
        ..SearchQuery::default()
    };
    assert!(matches!(bank.search(&lonely), Err(BankError::Input(_))));
    let missing = bank.get("42".parse().unwrap()).unwrap_err();
    assert!(matches!(missing, BankError::NotFound(Missing::Entry(_))));
}

#[test]
fn projects_and_collections_count_their_entries() {
    let (_directory, bank) = bank();
    let (summary, created) = bank.create_project(&slug("shangdi"), "the mmorpg").unwrap();
    assert!(created);
    assert_eq!(summary.entries, 0);
    bank.add(&png(8, 8, 5), &new_entry("cat"), &owner()).unwrap();
    let projects = bank.projects().unwrap();
    let names: Vec<&str> = projects.iter().map(|project| project.name.as_str()).collect();
    assert_eq!(names, ["enderbot", "shangdi"]);
    let collections = bank.collections(&slug("enderbot")).unwrap();
    assert_eq!(collections.first().unwrap().entries, 1);
    assert!(matches!(
        bank.collections(&slug("nowhere")),
        Err(BankError::NotFound(Missing::Project(_)))
    ));
}

#[cfg(test)]
fn write_batch(root: &Path) {
    let batch = root.join("2026-11-21-octopus-pet");
    fs::create_dir_all(batch.join("sources/anim/north")).unwrap();
    fs::write(batch.join("sources/concept.png"), png(64, 64, 10)).unwrap();
    fs::write(batch.join("sources/anim/north/frame_0.png"), png(32, 32, 11)).unwrap();
    fs::write(batch.join("sources/anim/frame_0.png"), png(32, 32, 12)).unwrap();
    fs::write(batch.join("sources/broken.png"), b"not a png").unwrap();
    fs::write(
        batch.join("manifest.json"),
        r#"{"purpose":"octopus pet","api_key":"hidden","jobs":[
            {"name":"concept","description":"purple octopus","seed":11,"output":"sources/concept.png"},
            {"name":"walk","description":"north walk","output":"sources/anim/north"}]}"#,
    )
    .unwrap();
}

#[test]
fn an_import_links_manifest_jobs_and_runs_twice_without_duplicates() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    };
    let report = bank.import(&incoming, &options, &owner()).unwrap();
    assert_eq!((report.collections, report.added, report.linked), (1, 3, 2));
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.dropped_secrets, ["api_key"]);
    let collection = slug("2026-11-21-octopus-pet");
    let summary = bank.collections(&slug("enderbot")).unwrap();
    assert_eq!(summary.first().unwrap().purpose, "octopus pet");
    let query = SearchQuery {
        project: Some(slug("enderbot")),
        collection: Some(collection),
        text: Some("north walk".to_owned()),
        ..SearchQuery::default()
    };
    let linked = bank.search(&query).unwrap();
    assert_eq!(linked.total, 1);
    assert_eq!(
        linked.entries.first().unwrap().name.as_str(),
        "sources:anim:north:frame_0"
    );
    let again = bank.import(&incoming, &options, &owner()).unwrap();
    assert_eq!((again.added, again.skipped), (0, 3));
}

#[test]
fn a_dry_run_writes_nothing() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: true,
    };
    let report = bank.import(&incoming, &options, &owner()).unwrap();
    assert_eq!(report.added, 4);
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, 0);
}

#[test]
fn an_export_writes_the_manifest_and_folders_back() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    };
    bank.import(&incoming, &options, &owner()).unwrap();
    let target = directory.path().join("out");
    let report = bank
        .export(&slug("enderbot"), &slug("2026-11-21-octopus-pet"), &target)
        .unwrap();
    assert_eq!(report.images, 3);
    assert_eq!(
        fs::read(target.join("sources/sources/anim/north/frame_0.png")).unwrap(),
        png(32, 32, 11)
    );
    let manifest = fs::read_to_string(target.join("manifest.json")).unwrap();
    assert!(manifest.contains("purple octopus"));
    assert!(matches!(
        bank.export(&slug("enderbot"), &slug("2026-11-21-octopus-pet"), &target),
        Err(BankError::Input(_))
    ));
}

#[cfg(test)]
fn import_options(dry_run: bool) -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run,
    }
}

#[test]
fn a_file_name_too_long_is_a_failure_and_the_import_goes_on() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("long-names");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join(format!("{}.png", "a".repeat(201))), png(8, 8, 20)).unwrap();
    fs::write(batch.join("short.png"), png(8, 8, 21)).unwrap();
    let dry = bank.import(&incoming, &import_options(true), &owner()).unwrap();
    assert_eq!((dry.added, dry.failures.len()), (1, 1));
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (1, 1));
    assert!(
        report
            .failures
            .first()
            .unwrap()
            .path
            .ends_with(format!("{}.png", "a".repeat(201)))
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, 1);
}

#[test]
fn a_malformed_manifest_fails_its_batch_until_it_is_fixed() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("broken-batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("hero.png"), png(8, 8, 22)).unwrap();
    fs::write(batch.join("manifest.json"), r#"{"jobs":[{"name":"hero",}"#).unwrap();
    let dry = bank.import(&incoming, &import_options(true), &owner()).unwrap();
    assert_eq!((dry.added, dry.linked), (0, 0));
    assert_eq!(dry.failures.len(), 1);
    assert!(dry.failures.first().unwrap().path.ends_with("manifest.json"));
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (0, 1));
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, 0);
    fs::write(
        batch.join("manifest.json"),
        r#"{"jobs":[{"name":"hero","description":"a knight","seed":3}]}"#,
    )
    .unwrap();
    let fixed = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((fixed.added, fixed.linked, fixed.failures.len()), (1, 1, 0));
}

#[test]
fn a_manifest_that_is_not_an_object_fails_its_batch() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("list-batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("hero.png"), png(8, 8, 26)).unwrap();
    fs::write(batch.join("manifest.json"), "[]").unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures.len()), (0, 1));
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, 0);
}

#[test]
fn each_dropped_secret_is_listed_once() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("secrets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("a.png"), png(8, 8, 23)).unwrap();
    fs::write(batch.join("b.png"), png(8, 8, 24)).unwrap();
    fs::write(
        batch.join("manifest.json"),
        r#"{"api_key":"k","jobs":[{"name":"a","token":"t"},{"name":"b","token":"u"}]}"#,
    )
    .unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(report.dropped_secrets, ["api_key", "token"]);
}

#[test]
fn a_search_in_an_unknown_project_or_collection_is_not_found() {
    let (_directory, bank) = bank();
    bank.add(&png(8, 8, 25), &new_entry("cat"), &owner()).unwrap();
    let unknown_project = SearchQuery {
        project: Some(slug("nowhere")),
        ..SearchQuery::default()
    };
    assert!(matches!(
        bank.search(&unknown_project),
        Err(BankError::NotFound(Missing::Project(_)))
    ));
    let unknown_collection = SearchQuery {
        project: Some(slug("enderbot")),
        collection: Some(slug("nowhere")),
        ..SearchQuery::default()
    };
    assert!(matches!(
        bank.search(&unknown_collection),
        Err(BankError::NotFound(Missing::Collection { .. }))
    ));
    let known = SearchQuery {
        project: Some(slug("enderbot")),
        collection: Some(slug("pets")),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&known).unwrap().total, 1);
}

#[test]
fn a_failing_export_leaves_the_target_as_it_was() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    bank.import(&incoming, &import_options(false), &owner()).unwrap();
    let project = slug("enderbot");
    let collection = slug("2026-11-21-octopus-pet");
    let query = SearchQuery {
        project: Some(project.clone()),
        collection: Some(collection.clone()),
        ..SearchQuery::default()
    };
    let last = bank
        .search(&query)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.name.as_str() == "sources:anim:north:frame_0")
        .unwrap();
    let hash = last.image.hash.as_str();
    fs::remove_file(directory.path().join(format!(
        "data/blobs/{}/{hash}.png",
        hash.get(..2).unwrap_or_default()
    )))
    .unwrap();
    let target = directory.path().join("out");
    fs::create_dir(&target).unwrap();
    assert!(matches!(
        bank.export(&project, &collection, &target),
        Err(BankError::Io { .. })
    ));
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    let leftovers = fs::read_dir(directory.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".imagebank-export")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[cfg(unix)]
#[test]
fn an_export_folder_is_readable_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    bank.import(&incoming, &import_options(false), &owner()).unwrap();
    let target = directory.path().join("out");
    bank.export(&slug("enderbot"), &slug("2026-11-21-octopus-pet"), &target)
        .unwrap();
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn a_target_that_names_no_folder_is_refused_before_any_write() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    bank.import(&incoming, &import_options(false), &owner()).unwrap();
    let empty = directory.path().join("empty");
    fs::create_dir(&empty).unwrap();
    for target in [empty.join("."), empty.join(".."), Path::new("/").to_owned()] {
        assert!(matches!(
            bank.export(&slug("enderbot"), &slug("2026-11-21-octopus-pet"), &target),
            Err(BankError::Input(_))
        ));
    }
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    let leftovers = fs::read_dir(&empty)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".imagebank-export")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_malformed_manifest_under_a_dry_run_counts_nothing_for_its_batch() {
    let (directory, bank) = bank();
    let root = directory.path().join("batches");
    let batch = root.join("2026-11-21-broken");
    fs::create_dir_all(batch.join("sources")).unwrap();
    fs::write(batch.join("sources/concept.png"), png(8, 8, 1)).unwrap();
    fs::write(batch.join("manifest.json"), "{ not json").unwrap();
    let report = bank.import(&root, &import_options(true), &owner()).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.added, 0);
    assert_eq!(report.linked, 0);
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].path.ends_with("manifest.json"));
}

#[test]
fn same_stem_images_of_one_batch_are_all_added_under_distinct_names() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("casino.png"), png(8, 8, 30)).unwrap();
    fs::write(batch.join("casino.jpg"), png(8, 8, 31)).unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.skipped, report.failures.len()), (2, 0, 0));
    let query = SearchQuery {
        project: Some(slug("enderbot")),
        collection: Some(slug("pets")),
        ..SearchQuery::default()
    };
    let mut names: Vec<String> = bank
        .search(&query)
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.name.to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["casino:jpg", "casino:png"]);
    let again = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((again.added, again.skipped), (0, 2));
}

#[test]
fn a_batch_folder_whose_name_is_not_a_slug_is_a_failure_and_the_others_go_on() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let good = incoming.join("good");
    let bad = incoming.join("!!!");
    fs::create_dir_all(&good).unwrap();
    fs::create_dir_all(&bad).unwrap();
    fs::write(good.join("a.png"), png(8, 8, 40)).unwrap();
    fs::write(bad.join("b.png"), png(8, 8, 41)).unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.collections, report.added), (1, 1));
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures.first().unwrap().path.ends_with("!!!"));
}
