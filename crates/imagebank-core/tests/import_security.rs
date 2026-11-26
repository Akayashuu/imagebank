//! The import never follows a link and keeps secrets and absolute paths out of the bank.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

use imagebank_core::{Actor, Bank, ImportOptions, ImportReport, SearchQuery, Slug};

#[cfg(test)]
fn png(width: u32, height: u32, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[width.to_be_bytes(), height.to_be_bytes()].concat());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 3, b't', b'E', b'X', b't', b's', 0, salt, 0, 0, 0, 0]);
    bytes.extend_from_slice(b"\x00\x00\x00\x00IEND\x00\x00\x00\x00");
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
        "description": "https://user:hunter2@example.com/x",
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
    let dropped: u64 = report.dropped_keys.iter().map(|counted| counted.dropped).sum();
    assert!(dropped >= 7, "only {dropped} keys counted");
    let json = serde_json::to_string(&report).unwrap();
    for key in ["clientSecret", "accessToken", "secretKey", "githubToken"] {
        assert!(!json.contains(key), "{key} echoed in the report");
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

#[cfg(test)]
fn stored_text(bank: &Bank) -> String {
    let mut text = collection_metadata(bank);
    for entry in bank.search(&SearchQuery::default()).unwrap().entries {
        text.push_str(entry.name.as_str());
        text.push_str(entry.source_path.as_deref().unwrap_or_default());
        if let Some(generation) = &entry.generation {
            text.push_str(&serde_json::Value::Object(generation.options.clone()).to_string());
            text.push_str(generation.prompt.as_deref().unwrap_or_default());
            text.push_str(generation.negative.as_deref().unwrap_or_default());
            text.push_str(generation.model.as_deref().unwrap_or_default());
        }
    }
    text
}

#[cfg(test)]
fn job(extra: &str) -> String {
    format!(r#"{{"purpose":"pets","jobs":[{{"name":"photo",{extra}}}]}}"#)
}

#[cfg(test)]
fn imported_manifest(manifest: &str) -> (Fixture, String) {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 5)).unwrap();
    fs::write(batch.join("manifest.json"), manifest).unwrap();
    import(&fixture);
    let text = stored_text(&fixture.bank);
    (fixture, text)
}

#[cfg(test)]
fn leaked<'a>(text: &str, markers: &[&'a str]) -> Vec<&'a str> {
    markers
        .iter()
        .copied()
        .filter(|marker| text.contains(marker))
        .collect()
}

#[test]
fn compound_secret_keys_are_dropped_from_the_stored_bank() {
    let manifest = job(
        r#""dbpassword":"LEAK-DBPASS","githubtoken":"LEAK-GHTOKEN","clientsecret":"LEAK-CLSECRET",
        "SECRETKEY":"LEAK-SECRETKEY","tokenvalue":"LEAK-TOKENVALUE","passphrase":"LEAK-PASSPHRASE",
        "credentials":"LEAK-CREDENTIALS","pwd":"LEAK-PWD","signing_key":"LEAK-SIGNKEY""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(
        &text,
        &[
            "LEAK-DBPASS",
            "LEAK-GHTOKEN",
            "LEAK-CLSECRET",
            "LEAK-SECRETKEY",
            "LEAK-TOKENVALUE",
            "LEAK-PASSPHRASE",
            "LEAK-CREDENTIALS",
            "LEAK-PWD",
            "LEAK-SIGNKEY",
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn credential_shapes_in_values_are_redacted_from_the_stored_bank() {
    let manifest = job(
        r#""negative":"sk_live_LEAKSTRIPE1234","cookieheader":"Cookie: sid=LEAKCOOKIE9; role=admin",
        "notes":"jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJMRUFLSldUIn0.c2ln""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(
        &text,
        &["LEAKSTRIPE1234", "LEAKCOOKIE9", "eyJzdWIiOiJMRUFLSldUIn0"],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn ordinary_prompts_with_secret_words_are_stored_untouched() {
    let manifest = job(
        r#""description":"a token: a gold coin on a table","negative":"a bearer carrying a sword across the hall""#,
    );
    let (fixture, _) = imported_manifest(&manifest);
    let generation = fixture
        .bank
        .search(&SearchQuery::default())
        .unwrap()
        .entries
        .remove(0)
        .generation
        .unwrap();
    assert_eq!(
        generation.prompt.as_deref(),
        Some("a token: a gold coin on a table")
    );
    assert_eq!(
        generation.negative.as_deref(),
        Some("a bearer carrying a sword across the hall")
    );
}

#[test]
fn zwj_emoji_and_persian_zwnj_names_are_imported() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(
        batch.join("family-\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467}.png"),
        png(4, 4, 8),
    )
    .unwrap();
    fs::write(
        batch.join("\u{06a9}\u{062a}\u{0627}\u{0628}\u{200c}\u{0647}\u{0627}.png"),
        png(4, 5, 9),
    )
    .unwrap();
    assert_eq!(import(&fixture).added, 2);
}

#[test]
fn key_spellings_that_slip_past_plain_matching_are_dropped() {
    let manifest = job(
        r#""x-api-key":"LEAK-XAPI","AWS_SECRET_ACCESS_KEY":"LEAK-AWSSEC","api_key2":"LEAK-APIKEY2",
        "api2key":"LEAK-API2KEY","tok3n":"LEAK-TOK3N","pass_word":"LEAK-PASSWORD2","p4ssword":"LEAK-P4SS",
        "aws_session_token":"LEAK-SESSTOK""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(
        &text,
        &[
            "LEAK-XAPI",
            "LEAK-AWSSEC",
            "LEAK-APIKEY2",
            "LEAK-API2KEY",
            "LEAK-TOK3N",
            "LEAK-PASSWORD2",
            "LEAK-P4SS",
            "LEAK-SESSTOK",
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn counter_keys_holding_opaque_strings_are_dropped() {
    let manifest = job(
        r#""prompttoken":"LEAK-PTOKEN-Xq7LmN2pR9sT4vW8","tokens":"LEAK-TOKENS-opaque",
        "maxtokens":"LEAK-MAXTOK","prompt_tokens":"LEAK-PTOKENS","prompttoken2":"LEAK-PT2""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(
        &text,
        &[
            "LEAK-PTOKEN-",
            "LEAK-TOKENS",
            "LEAK-MAXTOK",
            "LEAK-PTOKENS",
            "LEAK-PT2",
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn nested_secret_keys_in_arrays_and_at_the_root_are_dropped() {
    let manifest = r#"{"purpose":"pets","extra":{"x":[{"password":"LEAK-ROOTPW"}]},
        "jobs":[{"name":"photo","meta":[[{"clientSecret":"LEAK-NEST1"}]],"deep":{"a":{"b":[{"Secret":"LEAK-NEST2"}]}}}]}"#;
    let (_fixture, text) = imported_manifest(manifest);
    let found = leaked(&text, &["LEAK-ROOTPW", "LEAK-NEST1", "LEAK-NEST2"]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_joiner_that_touches_ascii_cannot_make_a_name_look_like_another() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("pay\u{200d}pal.png"), png(4, 4, 11)).unwrap();
    fs::write(batch.join("paypal.png"), png(4, 5, 12)).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 1);
    assert_eq!(
        failure_paths(&report),
        [PathBuf::from("batch/pay\u{200d}pal.png")]
    );
    let names: Vec<String> = fixture
        .bank
        .search(&SearchQuery::default())
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.name.as_str().to_owned())
        .collect();
    assert_eq!(names, ["paypal"]);
}

#[test]
fn real_jwt_stripe_and_cookie_shapes_leave_no_trace() {
    let manifest = job(
        r#""j":"jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJMRUFLSldUIn0.c2ln","s":"sk_live_LEAKSTRIPE1234",
        "c":"Cookie: sid=LEAKCOOKIE9; role=admin""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(
        &text,
        &["eyJzdWIiOiJMRUFLSldUIn0", "LEAKSTRIPE1234", "LEAKCOOKIE9"],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn secrets_under_digit_keys_and_authorization_headers_leave_no_trace() {
    let manifest = job(
        r#""api2key":"Zq8LmPw7RtYv9BnKx3Hd","tok3n":"Zq8LmPw7RtYv9BnKx3Hd","p4ssword":"hunter2",
        "password":"hunter2","prompttoken":"Zq8LmPw7RtYv9BnKx3Hd","tokens":"Zq8LmPw7RtYv9BnKx3Hd",
        "note":"Authorization: Basic dXNlcjpwYXNzd29yZA==","memo":"db password: hunter2hunter2hunter2",
        "memo2":"password: hunter2""#,
    );
    let (_fixture, text) = imported_manifest(&manifest);
    let found = leaked(&text, &["Zq8LmPw7RtYv9BnKx3Hd", "hunter2", "dXNlcjpwYXNzd29yZA"]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_manifest_symlinked_to_dev_zero_is_refused() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 13)).unwrap();
    symlink("/dev/zero", batch.join("manifest.json")).unwrap();
    let report = import(&fixture);
    assert_eq!(report.added, 0);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/manifest.json")]);
    assert!(
        report.failures[0].reason.contains("a link is not followed"),
        "{:?}",
        report.failures
    );
}

#[test]
fn a_manifest_fifo_is_refused_and_its_batch_is_skipped() {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(4, 4, 14)).unwrap();
    let fifo = batch.join("manifest.json");
    assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let report = import(&fixture);
    assert_eq!(report.added, 0);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/manifest.json")]);
    assert!(
        report.failures[0].reason.contains("not a regular file"),
        "{:?}",
        report.failures
    );
}
