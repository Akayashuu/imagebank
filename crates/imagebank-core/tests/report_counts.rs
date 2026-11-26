//! The import report counts dropped and redacted secrets and never echoes a key name.

use std::fs;

use imagebank_core::ImportOptions;

mod support;

use support::{bank, owner, png, slug};

#[test]
fn a_dropped_key_name_never_reaches_the_report() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("2026-11-26-pets");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(8, 8, 41)).unwrap();
    fs::write(
        batch.join("manifest.json"),
        r#"{"purpose":"pets","sk_live_LEAKKEY12345678":"x","jobs":[{"name":"photo","token":"LEAKJOB1"}]}"#,
    )
    .unwrap();
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    };
    let report = bank.import(&incoming, &options, &owner()).unwrap();
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("LEAKKEY"), "{json}");
    assert!(!json.contains("sk_live"), "{json}");
    assert!(!json.contains("token"), "{json}");
}
