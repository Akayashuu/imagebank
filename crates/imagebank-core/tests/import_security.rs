//! The import never follows a link and keeps secrets and absolute paths out of the bank.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use imagebank_core::{Actor, Bank, ImportOptions, ImportReport, SearchQuery, Slug};

#[cfg(test)]
fn png(width: u32, height: u32, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
struct Fixture {
    _work: tempfile::TempDir,
    import: PathBuf,
    outside: PathBuf,
    bank: Bank,
}

#[cfg(test)]
fn fixture() -> Fixture {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    let outside = work.path().join("outside");
    fs::create_dir_all(&import).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    Fixture {
        _work: work,
        import,
        outside,
        bank,
    }
}

#[cfg(test)]
fn options() -> ImportOptions {
    ImportOptions {
        project: "sec-proj".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    }
}

#[cfg(test)]
fn actor() -> Actor {
    "sec".parse().unwrap()
}

#[cfg(test)]
fn project() -> Slug {
    "sec-proj".parse().unwrap()
}

#[cfg(test)]
fn import(fixture: &Fixture) -> ImportReport {
    fixture
        .bank
        .import(&fixture.import, &options(), &actor())
        .unwrap()
}

#[cfg(test)]
fn imported_sources(bank: &Bank) -> Vec<Option<String>> {
    bank.search(&SearchQuery::default())
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.source_path)
        .collect()
}

#[cfg(test)]
fn collection_metadata(bank: &Bank) -> String {
    bank.collections(&project())
        .unwrap_or_default()
        .into_iter()
        .map(|collection| serde_json::Value::Object(collection.metadata).to_string())
        .collect()
}

#[cfg(test)]
fn failure_paths(report: &ImportReport) -> Vec<PathBuf> {
    report
        .failures
        .iter()
        .map(|failure| failure.path.clone())
        .collect()
}

#[test]
fn a_symlinked_batch_folder_is_refused_and_its_images_are_not_read() {
    let fixture = fixture();
    fs::write(fixture.outside.join("photo.png"), png(4, 4, 1)).unwrap();
    symlink(&fixture.outside, fixture.import.join("leak")).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 0);
    assert_eq!(failure_paths(&report), [PathBuf::from("leak")]);
    assert_eq!(imported_sources(&fixture.bank), Vec::<Option<String>>::new());
}

#[test]
fn a_symlinked_image_is_refused_and_reported_while_real_images_go_on() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(fixture.outside.join("secret.png"), png(4, 4, 2)).unwrap();
    fs::write(batch.join("real.png"), png(4, 4, 3)).unwrap();
    symlink(fixture.outside.join("secret.png"), batch.join("linked.png")).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 1);
    assert!(failure_paths(&report).contains(&PathBuf::from("batch/linked.png")));
    assert_eq!(
        imported_sources(&fixture.bank),
        [Some("batch/real.png".to_owned())]
    );
}

#[test]
fn a_symlinked_manifest_is_refused_and_its_secrets_never_reach_the_bank() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 4)).unwrap();
    let creds = fixture.outside.join("creds.json");
    fs::write(&creds, r#"{"purpose":"pets","clientSecret":"CS-123"}"#).unwrap();
    symlink(&creds, batch.join("manifest.json")).unwrap();
    let report = import(&fixture);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/manifest.json")]);
    assert_eq!(report.added, 0);
    assert!(!collection_metadata(&fixture.bank).contains("CS-123"));
}

#[test]
fn a_symlink_inside_a_batch_folder_is_not_descended() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 5)).unwrap();
    fs::create_dir_all(fixture.outside.join("more")).unwrap();
    fs::write(fixture.outside.join("more/far.png"), png(4, 4, 6)).unwrap();
    symlink(&fixture.outside, batch.join("nested")).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 1);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/nested")]);
    assert_eq!(
        imported_sources(&fixture.bank),
        [Some("batch/photo.png".to_owned())]
    );
}

#[test]
fn source_paths_are_relative_to_the_import_folder() {
    let fixture = fixture();
    let batch = fixture.import.join("2026-11-21-pets");
    fs::create_dir_all(batch.join("sources")).unwrap();
    fs::write(batch.join("sources/casino_a.png"), png(4, 4, 7)).unwrap();
    import(&fixture);
    let sources = imported_sources(&fixture.bank);
    assert_eq!(sources, [Some("2026-11-21-pets/sources/casino_a.png".to_owned())]);
    let absolute = fixture.import.display().to_string();
    assert!(sources.iter().flatten().all(|source| !source.contains(&absolute)));
}

#[test]
fn camel_case_and_value_secrets_are_dropped_or_redacted_everywhere() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 8)).unwrap();
    let manifest = r#"{
        "purpose": "pets",
        "clientSecret": "camel-1",
        "accessToken": "camel-2",
        "secretKey": "camel-3",
        "githubToken": "camel-4",
        "notes": "run with Authorization: Bearer ghp_VALUELEAK",
        "endpoint": "https://user:hunter2@example.com/x",
        "env": "OPENAI_API_KEY=sk-live-VALUELEAK",
        "nested": {"items": [{"password": "x", "keep": {"github_token": ["ghp_ARRAYLEAK"]}}]},
        "jobs": [{"name": "photo", "description": "d", "clientSecret": "job-camel"}]
    }"#;
    fs::write(batch.join("manifest.json"), manifest).unwrap();
    let report = import(&fixture);
    let metadata = collection_metadata(&fixture.bank);
    let options_text: String = fixture
        .bank
        .search(&SearchQuery::default())
        .unwrap()
        .entries
        .into_iter()
        .filter_map(|entry| {
            entry
                .generation
                .map(|generation| serde_json::Value::Object(generation.options).to_string())
        })
        .collect();
    for leak in ["camel-", "VALUELEAK", "ARRAYLEAK", "job-camel", "hunter2"] {
        assert!(!metadata.contains(leak), "{leak} in metadata");
        assert!(!options_text.contains(leak), "{leak} in options");
    }
    assert!(metadata.contains("https://example.com/x"));
    for key in [
        "clientSecret",
        "accessToken",
        "secretKey",
        "githubToken",
        "password",
        "github_token",
        "notes",
        "endpoint",
        "env",
    ] {
        assert!(
            report.dropped_secrets.iter().any(|dropped| dropped == key),
            "{key} not reported"
        );
    }
}

#[test]
fn an_image_declaring_absurd_dimensions_is_a_failure_not_an_import() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("huge.png"), png(u32::MAX, u32::MAX, 9)).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 0);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/huge.png")]);
    assert_eq!(imported_sources(&fixture.bank), Vec::<Option<String>>::new());
}
