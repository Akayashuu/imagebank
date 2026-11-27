//! An import stores the scrubbed entry: a secret key and a token in a job never reach the bank.

use std::fs;

use imagebank_core::{Actor, Bank, ImportOptions, SearchQuery, Slug};

#[path = "support/png.rs"]
mod png;

use png::png;

const SECRET_KEY_VALUE: &str = "sk-LEAKKEY123456789";
const TOKEN_VALUE: &str = "sk-LEAKTOKEN123456789";

#[cfg(test)]
fn import_one_job_with_secrets() -> String {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    let batch = import.join("batch");
    fs::create_dir_all(batch.join("images")).unwrap();
    fs::write(batch.join("images").join("photo_0000.png"), png(4, 4, 1)).unwrap();
    let manifest = format!(
        r#"{{"purpose":"pets","jobs":[{{"name":"photo","description":"a fox, token {TOKEN_VALUE}","api_key":"{SECRET_KEY_VALUE}","steps":20,"candidates":["x"],"output":"images"}}]}}"#
    );
    fs::write(batch.join("manifest.json"), manifest).unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "secret-proj".parse::<Slug>().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "scrub".parse().unwrap();
    let report = bank.import(&import, &options, &actor).unwrap();
    assert_eq!(report.added, 1, "{:?}", report.failures);
    let stored = bank.search(&SearchQuery::default()).unwrap().entries;
    serde_json::to_string(&stored).unwrap()
}

#[test]
fn an_import_stores_no_secret_key_and_no_token_from_its_job() {
    let stored = import_one_job_with_secrets();
    assert!(!stored.contains("LEAK"), "{stored}");
    assert!(!stored.contains("api_key"), "{stored}");
    assert!(stored.contains("steps"), "{stored}");
}
