//! Importing generation batches end to end against a real directory.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use imagebank_core::{ImportOptions, ImportReport, MAX_PROMPT_BYTES, SearchQuery};

#[path = "support/imports.rs"]
mod imports;
mod support;

use imports::{import_options, write_batch};
use support::{bank, owner, png, slug};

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
    assert_eq!(report.failures().len(), 1);
    assert_eq!(dropped_total(&report), 1);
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
    assert_eq!(linked.total, Some(1));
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
    assert_eq!((report.added, report.linked, report.failures().len()), (3, 2, 1));
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(0));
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
    assert_eq!((dry.added, dry.failures().len()), (1, 1));
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures().len()), (1, 1));
    assert!(
        report
            .failures()
            .first()
            .unwrap()
            .path
            .ends_with(format!("{}.png", "a".repeat(201)))
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(1));
}

#[test]
fn a_prompt_over_the_cap_is_one_failure_and_the_batch_goes_on() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("one.png"), png(8, 8, 30)).unwrap();
    fs::write(batch.join("two.png"), png(8, 8, 31)).unwrap();
    fs::write(batch.join("three.png"), png(8, 8, 32)).unwrap();
    let prompt = "word ".repeat(MAX_PROMPT_BYTES / 5 + 1);
    fs::write(
        batch.join("manifest.json"),
        format!(r#"{{"jobs":[{{"name":"two","prompt":"{prompt}","seed":1}}]}}"#),
    )
    .unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures().len()), (2, 2));
    assert!(report.failures()[1].path.ends_with("two.png"));
    assert!(
        report
            .failures()
            .iter()
            .all(|failure| failure.reason.contains("above the limit of 16384 bytes"))
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(2));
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
    assert_eq!(dry.failures().len(), 1);
    assert!(dry.failures().first().unwrap().path.ends_with("manifest.json"));
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures().len()), (0, 1));
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(0));
    fs::write(
        batch.join("manifest.json"),
        r#"{"jobs":[{"name":"hero","description":"a knight","seed":3}]}"#,
    )
    .unwrap();
    let fixed = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((fixed.added, fixed.linked, fixed.failures().len()), (1, 1, 0));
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
    assert_eq!((report.added, report.failures().len()), (0, 1));
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(0));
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
    assert_eq!(dropped_total(&report), 3);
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
    assert_eq!(report.failures().len(), 1);
    assert!(report.failures()[0].path.ends_with("manifest.json"));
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
    assert_eq!((report.added, report.skipped, report.failures().len()), (2, 0, 0));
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
    assert_eq!(report.failures().len(), 1);
    assert!(report.failures().first().unwrap().path.ends_with("!!!"));
}

#[test]
fn a_refused_image_with_a_matching_job_is_neither_added_nor_linked() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("bad.png"), b"not an image at all").unwrap();
    fs::write(
        batch.join("manifest.json"),
        r#"{"jobs":[{"name":"bad","prompt":"x","seed":1}]}"#,
    )
    .unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.linked, report.failures().len()), (0, 0, 1));
}

#[test]
fn a_dry_run_reports_exactly_what_the_real_run_reports() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    let mut dry = bank.import(&incoming, &import_options(true), &owner()).unwrap();
    let real = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    dry.dry_run = false;
    assert_eq!(dry, real);
}

#[test]
fn a_file_name_that_is_not_utf8_is_a_failure_and_the_others_go_on() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join(OsStr::from_bytes(b"\xff.png")), png(8, 8, 1)).unwrap();
    fs::write(batch.join(OsStr::from_bytes(b"\xfe.png")), png(8, 8, 2)).unwrap();
    fs::write(batch.join("good.png"), png(8, 8, 3)).unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!((report.added, report.failures().len()), (1, 2));
    let mut failed: Vec<_> = report
        .failures()
        .iter()
        .map(|failure| failure.path.clone())
        .collect();
    failed.sort();
    assert_eq!(
        failed,
        vec![
            PathBuf::from("pets").join(OsStr::from_bytes(b"\xfe.png")),
            PathBuf::from("pets").join(OsStr::from_bytes(b"\xff.png"))
        ]
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(1));
}

#[test]
fn a_batch_folder_name_that_is_not_utf8_is_a_failure_not_a_renamed_collection() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join(OsStr::from_bytes(b"pets\xff"));
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("a.png"), png(8, 8, 1)).unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    assert_eq!(
        (report.collections, report.added, report.failures().len()),
        (0, 0, 1)
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(0));
}

#[test]
fn an_image_at_the_root_next_to_batch_folders_is_a_failure_not_silently_skipped() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    fs::write(incoming.join("loose.png"), png(8, 8, 9)).unwrap();
    let report = bank.import(&incoming, &import_options(false), &owner()).unwrap();
    let loose = PathBuf::from("loose.png");
    assert!(
        report.failures().iter().any(|failure| failure.path == loose),
        "{:?}",
        report.failures()
    );
}

#[test]
fn a_link_in_the_import_is_listed_as_a_failure_and_never_followed() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_batch(&incoming);
    let outside = directory.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.png"), png(8, 8, 21)).unwrap();
    let sources = incoming.join("2026-11-21-octopus-pet/sources");
    let linked_file = PathBuf::from("2026-11-21-octopus-pet/sources/linked.png");
    let linked_folder = PathBuf::from("2026-11-21-octopus-pet/sources/linked_folder");
    symlink(outside.join("secret.png"), sources.join("linked.png")).unwrap();
    symlink(&outside, sources.join("linked_folder")).unwrap();
    for dry_run in [true, false] {
        let report = bank
            .import(&incoming, &import_options(dry_run), &owner())
            .unwrap();
        for link in [&linked_file, &linked_folder] {
            assert!(
                report.failures().iter().any(|failure| &failure.path == link),
                "dry_run={dry_run}: {:?}",
                report.failures()
            );
        }
        assert_eq!(report.added, 3, "dry_run={dry_run}");
    }
}

#[test]
fn a_batch_folder_that_links_outside_the_root_is_not_imported() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    fs::create_dir_all(&incoming).unwrap();
    let outside = directory.path().join("outside/batch-x");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("owned.png"), png(8, 8, 31)).unwrap();
    let linked = PathBuf::from("linkdir");
    symlink(&outside, incoming.join("linkdir")).unwrap();
    for dry_run in [true, false] {
        let report = bank
            .import(&incoming, &import_options(dry_run), &owner())
            .unwrap();
        assert!(
            report.failures().iter().any(|failure| failure.path == linked),
            "dry_run={dry_run}: {:?}",
            report.failures()
        );
        assert_eq!(report.added, 0, "dry_run={dry_run}");
        assert_eq!(report.collections, 0, "dry_run={dry_run}");
    }
}

fn dropped_total(report: &ImportReport) -> u64 {
    report.dropped_keys.iter().map(|counted| counted.dropped).sum()
}
