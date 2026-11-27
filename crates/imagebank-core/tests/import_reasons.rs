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
        .failures
        .iter()
        .map(|failure| failure.reason.as_str())
        .collect();
    assert!(!reasons.is_empty(), "{report:?}");
    for reason in reasons {
        assert!(!reason.contains("markervalue"), "{reason}");
        assert!(!reason.contains("at line"), "{reason}");
    }
}
