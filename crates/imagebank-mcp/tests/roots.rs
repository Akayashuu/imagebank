//! Which local paths the MCP server reads for `bank_add` and `bank_import`.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use imagebank_core::Bank;
use imagebank_mcp::{AllowedRoots, McpServer, RootError};
use serde_json::{Value, json};
use tempfile::TempDir;

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 16, 0, 0, 0, 16, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IDAT", &[1]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&kind, data).to_be_bytes());
    bytes
}

#[cfg(test)]
fn crc32(kind: &[u8], data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in kind.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
fn tool_call(base: &Path, roots: AllowedRoots, name: &str, arguments: &Value) -> Value {
    let bank = Bank::open(base.join("bank")).unwrap();
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    });
    let input = format!("{request}\n");
    let mut output = Vec::new();
    McpServer::new(bank, roots)
        .run(input.as_bytes(), &mut output)
        .unwrap();
    let reply: Value = serde_json::from_slice(&output).unwrap();
    reply["result"].clone()
}

#[cfg(test)]
fn add(base: &Path, roots: AllowedRoots, path: &Path) -> Value {
    tool_call(
        base,
        roots,
        "bank_add",
        &json!({"path": path, "project": "enderbot", "collection": "pets"}),
    )
}

#[cfg(test)]
fn assert_refused(result: &Value) {
    assert_eq!(
        result["isError"],
        json!(true),
        "the call should be refused: {result}"
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("allowed folders"),
        "refused for another reason: {text}"
    );
}

#[cfg(test)]
fn assert_admitted(result: &Value) {
    assert_ne!(
        result["isError"],
        json!(true),
        "the call should be admitted: {result}"
    );
}

#[cfg(test)]
fn layout() -> (TempDir, PathBuf, PathBuf) {
    let base = tempfile::tempdir().unwrap();
    let allowed = base.path().join("allowed");
    let outside = base.path().join("outside");
    fs::create_dir(&allowed).unwrap();
    fs::create_dir(&outside).unwrap();
    (base, allowed, outside)
}

#[cfg(test)]
fn roots_of(folder: &Path) -> AllowedRoots {
    AllowedRoots::new(vec![folder.to_path_buf()]).unwrap()
}

#[test]
fn a_file_inside_an_allowed_folder_is_added() {
    let (base, allowed, _outside) = layout();
    let image = allowed.join("casino_a.png");
    fs::write(&image, png(1)).unwrap();
    assert_admitted(&add(base.path(), roots_of(&allowed), &image));
}

#[test]
fn a_file_outside_the_allowed_folders_is_refused() {
    let (base, allowed, outside) = layout();
    let image = outside.join("casino_a.png");
    fs::write(&image, png(1)).unwrap();
    assert_refused(&add(base.path(), roots_of(&allowed), &image));
}

#[test]
fn a_missing_path_and_an_outside_path_are_refused_alike() {
    let (base, allowed, outside) = layout();
    fs::write(outside.join("casino_a.png"), png(1)).unwrap();
    let missing = add(base.path(), roots_of(&allowed), &allowed.join("absent.png"));
    let existing = add(base.path(), roots_of(&allowed), &outside.join("casino_a.png"));
    assert_refused(&missing);
    assert_refused(&existing);
    assert_eq!(missing["content"], existing["content"]);
}

#[test]
fn a_link_inside_an_allowed_folder_that_points_outside_is_refused() {
    let (base, allowed, outside) = layout();
    let target = outside.join("casino_a.png");
    fs::write(&target, png(1)).unwrap();
    let link = allowed.join("casino_link.png");
    symlink(&target, &link).unwrap();
    assert_refused(&add(base.path(), roots_of(&allowed), &link));
}

#[test]
fn a_path_with_parent_components_is_refused_even_when_it_ends_inside() {
    let (base, allowed, _outside) = layout();
    let image = allowed.join("casino_a.png");
    fs::write(&image, png(1)).unwrap();
    let dotted = allowed.join("..").join("allowed").join("casino_a.png");
    assert_refused(&add(base.path(), roots_of(&allowed), &dotted));
}

#[test]
fn without_any_allowed_folder_every_path_is_refused() {
    let (base, allowed, _outside) = layout();
    let image = allowed.join("casino_a.png");
    fs::write(&image, png(1)).unwrap();
    assert_refused(&add(base.path(), AllowedRoots::default(), &image));
}

#[test]
fn a_folder_outside_the_allowed_folders_is_not_imported() {
    let (base, allowed, outside) = layout();
    fs::write(outside.join("casino_a.png"), png(1)).unwrap();
    let result = tool_call(
        base.path(),
        roots_of(&allowed),
        "bank_import",
        &json!({"path": outside, "project": "enderbot", "dry_run": true}),
    );
    assert_refused(&result);
}

#[test]
fn a_folder_inside_an_allowed_folder_is_imported() {
    let (base, allowed, _outside) = layout();
    fs::write(allowed.join("casino_a.png"), png(1)).unwrap();
    let result = tool_call(
        base.path(),
        roots_of(&allowed),
        "bank_import",
        &json!({"path": allowed, "project": "enderbot", "dry_run": true}),
    );
    assert_admitted(&result);
}

#[test]
fn an_allowed_folder_that_does_not_exist_is_an_error() {
    let base = tempfile::tempdir().unwrap();
    let missing = base.path().join("missing");
    let error = AllowedRoots::new(vec![missing]).unwrap_err();
    assert!(matches!(error, RootError::Resolve { .. }));
}

#[test]
fn an_allowed_path_that_is_a_file_is_an_error() {
    let base = tempfile::tempdir().unwrap();
    let file = base.path().join("file.txt");
    fs::write(&file, b"not a folder").unwrap();
    let error = AllowedRoots::new(vec![file]).unwrap_err();
    assert!(matches!(error, RootError::NotAFolder { .. }));
}

#[test]
fn a_linked_batch_folder_pointing_outside_is_not_imported_under_an_allowed_root() {
    let (base, allowed, outside) = layout();
    let batch = outside.join("pets");
    fs::create_dir(&batch).unwrap();
    fs::write(batch.join("casino_a.png"), png(1)).unwrap();
    symlink(&batch, allowed.join("pets")).unwrap();
    let result = tool_call(
        base.path(),
        roots_of(&allowed),
        "bank_import",
        &json!({"path": allowed, "project": "enderbot", "dry_run": true}),
    );
    assert_admitted(&result);
    let text = result["content"][0]["text"].as_str().unwrap();
    let report: Value = serde_json::from_str(text).unwrap();
    assert_eq!(report["added"], json!(0), "{report}");
    assert_eq!(report["collections"], json!(0), "{report}");
    let listed = report["failures"].as_array().unwrap().iter().any(|failure| {
        failure["path"].as_str().unwrap().ends_with("pets")
            && failure["reason"].as_str().unwrap().contains("not followed")
    });
    assert!(listed, "the link should be listed as not followed: {report}");
}

#[test]
fn a_linked_manifest_in_an_allowed_batch_is_one_failure_and_its_batch_is_not_counted() {
    let (base, allowed, outside) = layout();
    let batch = allowed.join("pets");
    fs::create_dir(&batch).unwrap();
    fs::write(batch.join("casino_a.png"), png(2)).unwrap();
    let creds = outside.join("creds.json");
    fs::write(&creds, r#"{"purpose":"pets"}"#).unwrap();
    symlink(&creds, batch.join("manifest.json")).unwrap();
    let result = tool_call(
        base.path(),
        roots_of(&allowed),
        "bank_import",
        &json!({"path": allowed, "project": "enderbot", "dry_run": true}),
    );
    assert_admitted(&result);
    let text = result["content"][0]["text"].as_str().unwrap();
    let report: Value = serde_json::from_str(text).unwrap();
    assert_eq!(report["added"], json!(0), "{report}");
    assert_eq!(report["collections"], json!(0), "{report}");
    let failures = report["failures"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{report}");
    assert_eq!(failures[0]["path"], json!("pets/manifest.json"), "{report}");
    assert!(
        failures[0]["reason"]
            .as_str()
            .unwrap()
            .contains("a link is not followed"),
        "{report}"
    );
}
