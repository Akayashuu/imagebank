//! The bank's use cases, end to end against a real directory.

#[path = "support/entries.rs"]
mod entries;
#[path = "support/imports.rs"]
mod imports;
mod support;

use std::fs;
use std::path::Path;

use walkdir::WalkDir;

use imagebank_core::{
    AnnotationChange, BankError, ImportOptions, InvalidInput, JournalField, MAX_PAGE, Missing, Rating,
    SearchQuery, Status,
};

use entries::new_entry;
use imports::{import_options, write_batch};
use support::{bank, owner, png, slug};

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

#[cfg(test)]
fn blob_files(blobs: &Path) -> usize {
    WalkDir::new(blobs)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .count()
}

#[test]
fn a_taken_name_is_a_conflict_but_the_same_bytes_are_stored_once() {
    let (directory, bank) = bank();
    let bytes = png(16, 16, 2);
    bank.add(&bytes, &new_entry("dice"), &owner()).unwrap();
    let again = bank.add(&bytes, &new_entry("dice"), &owner()).unwrap_err();
    assert!(matches!(again, BankError::Conflict { .. }));
    let copy = bank.add(&bytes, &new_entry("dice-copy"), &owner()).unwrap();
    assert_eq!(blob_files(&directory.path().join("data/blobs")), 1);
    assert_eq!(copy.image.bytes, u64::try_from(bytes.len()).unwrap());
}

#[test]
fn a_refused_add_leaves_no_blob_behind() {
    let (directory, bank) = bank();
    bank.add(png(16, 16, 5), &new_entry("dice"), &owner()).unwrap();
    let rejected = bank
        .add(png(16, 16, 6), &new_entry("dice"), &owner())
        .unwrap_err();
    assert!(matches!(rejected, BankError::Conflict { .. }));
    assert_eq!(files_under(&directory.path().join("data").join("blobs")), 1);
    assert_eq!(bank.collect_garbage().unwrap().blobs_removed, 0);
}

#[cfg(test)]
fn files_under(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() { files_under(&path) } else { 1 }
        })
        .sum()
}

#[test]
fn search_filters_on_annotation_generation_and_text() {
    let (_directory, bank) = bank();
    let kept = bank.add(png(8, 8, 3), &new_entry("cat"), &owner()).unwrap();
    bank.add(png(8, 8, 4), &new_entry("dog"), &owner()).unwrap();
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
    assert_eq!(page.total, Some(1));
    assert_eq!(page.entries.first().unwrap().id, kept.id);
    let by_text = SearchQuery {
        text: Some("purple dog".to_owned()),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&by_text).unwrap().total, Some(1));
    let by_seed = SearchQuery {
        seed: Some(7),
        generator: Some(slug("pixellab")),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&by_seed).unwrap().total, Some(2));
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
    bank.add(png(8, 8, 5), &new_entry("cat"), &owner()).unwrap();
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

#[test]
fn a_search_in_an_unknown_project_or_collection_is_not_found() {
    let (_directory, bank) = bank();
    bank.add(png(8, 8, 25), &new_entry("cat"), &owner()).unwrap();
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
    assert_eq!(bank.search(&known).unwrap().total, Some(1));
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
fn a_target_that_names_no_folder_is_reported_as_given() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    bank.import(&incoming, &import_options(false), &owner()).unwrap();
    let empty = directory.path().join("empty");
    for target in [empty.join(".."), Path::new("/").to_owned()] {
        let error = bank
            .export(&slug("enderbot"), &slug("2026-11-21-octopus-pet"), &target)
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "{} names no folder of its own, give the new directory's name",
                target.display()
            )
        );
    }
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

#[cfg(test)]
fn exported_files(sources: &Path) -> Vec<String> {
    WalkDir::new(sources)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn entries_whose_names_map_to_one_file_each_keep_their_own_image() {
    let (directory, bank) = bank();
    bank.add(png(8, 8, 1), &new_entry("a:"), &owner()).unwrap();
    bank.add(png(8, 8, 2), &new_entry("a:_"), &owner()).unwrap();
    let target = directory.path().join("out");
    bank.export(&slug("enderbot"), &slug("pets"), &target).unwrap();
    assert_eq!(exported_files(&target.join("sources")).len(), 2);
}

#[test]
fn a_long_entry_name_is_exported_under_file_names_that_fit() {
    let (directory, bank) = bank();
    let folder = "é".repeat(150);
    bank.add(png(8, 8, 1), &new_entry(&"é".repeat(200)), &owner())
        .unwrap();
    bank.add(png(8, 8, 2), &new_entry(&format!("{folder}:x")), &owner())
        .unwrap();
    let target = directory.path().join("out");
    bank.export(&slug("enderbot"), &slug("pets"), &target).unwrap();
    let files = exported_files(&target.join("sources"));
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|file| file.len() <= 255), "{files:?}");
}

#[test]
fn a_text_search_folds_case_beyond_ascii() {
    let (_directory, bank) = bank();
    let mut entry = new_entry("octopus");
    if let Some(generation) = entry.generation.as_mut() {
        generation.prompt = Some("Un CAFÉ au lit".to_owned());
    }
    bank.add(png(32, 32, 1), &entry, &owner()).unwrap();
    for needle in ["café", "CAFÉ", "Café"] {
        let page = bank
            .search(&SearchQuery {
                text: Some(needle.to_owned()),
                ..SearchQuery::default()
            })
            .unwrap();
        assert_eq!(page.total, Some(1), "search for {needle}");
    }
}

#[test]
fn a_page_holds_one_to_the_maximum_entries_and_no_more() {
    let (_directory, bank) = bank();
    let largest = SearchQuery {
        limit: MAX_PAGE,
        ..SearchQuery::default()
    };
    bank.search(&largest).unwrap();
    let over = SearchQuery {
        limit: MAX_PAGE + 1,
        ..SearchQuery::default()
    };
    assert!(matches!(
        bank.search(&over),
        Err(BankError::Input(InvalidInput::Limit { limit: 501, max: 500 }))
    ));
    let none = SearchQuery {
        limit: 0,
        ..SearchQuery::default()
    };
    assert!(matches!(
        bank.search(&none),
        Err(BankError::Input(InvalidInput::Limit { limit: 0, .. }))
    ));
}
