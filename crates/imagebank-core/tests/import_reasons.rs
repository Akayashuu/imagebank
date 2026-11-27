//! A manifest that does not parse reaches the client as its own text, never the parser position.

use std::fs;

use imagebank_core::{Actor, Bank, ImportOptions};

fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[
        0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    bytes.extend_from_slice(b"\x00\x00\x00\x00IEND\x00\x00\x00\x00");
    bytes
}

#[test]
fn a_manifest_that_is_not_json_is_refused_with_its_own_text_only() {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    let batch = import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png()).unwrap();
    fs::write(batch.join("manifest.json"), "markervalue {").unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "reason-proj".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "reason".parse().unwrap();
    let report = bank.import(&import, &options, &actor).unwrap();
    let reasons: Vec<&str> = report
        .failures()
        .iter()
        .map(|failure| failure.reason.as_str())
        .collect();
    assert!(!reasons.is_empty(), "{report:?}");
    for reason in reasons {
        assert!(!reason.contains("markervalue"), "{reason}");
        assert!(!reason.contains("at line"), "{reason}");
    }
}

#[test]
fn a_manifest_that_cannot_be_read_gives_a_reason_without_its_path() {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    let batch = import.join("batch");
    fs::create_dir_all(batch.join("manifest.json")).unwrap();
    fs::write(batch.join("photo.png"), png()).unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "reason-proj".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "reason".parse().unwrap();
    let report = bank.import(&import, &options, &actor).unwrap();
    let failure = report
        .failures()
        .iter()
        .find(|failure| failure.path.ends_with("manifest.json"))
        .expect("the unreadable manifest is a failure");
    assert!(!failure.reason.contains("manifest.json"), "{}", failure.reason);
    assert!(
        !failure.reason.contains(&work.path().display().to_string()),
        "{}",
        failure.reason
    );
}
