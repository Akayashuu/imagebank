//! Replies to an MCP client never carry a host path, whatever fails.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use imagebank_core::Bank;
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Value, json};
use tempfile::TempDir;

#[path = "support/png.rs"]
mod png;

use png::png;

#[cfg(test)]
fn allowed(directory: &TempDir) -> PathBuf {
    let allowed = directory.path().join("allowed");
    fs::create_dir_all(&allowed).unwrap();
    allowed
}

#[cfg(test)]
fn session(directory: &TempDir, messages: &[Value]) -> Vec<String> {
    let input: String = messages
        .iter()
        .map(|message| message.to_string() + "\n")
        .collect();
    let bank = Bank::open(directory.path().join("bank")).unwrap();
    let roots = AllowedRoots::new(vec![allowed(directory)]).unwrap();
    let mut output = Vec::new();
    McpServer::new(bank, roots)
        .run(input.as_bytes(), &mut output)
        .unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| {
            let reply: Value = serde_json::from_str(line).unwrap();
            reply["result"]["content"][0]["text"].as_str().unwrap().to_owned()
        })
        .collect()
}

#[cfg(test)]
fn call(id: u64, name: &str, arguments: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

#[cfg(test)]
fn the_only_blob(bank: &Path) -> PathBuf {
    let shard = fs::read_dir(bank.join("blobs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::read_dir(shard).unwrap().next().unwrap().unwrap().path()
}

#[test]
fn an_import_of_a_file_names_it_without_its_directory() {
    let directory = tempfile::tempdir().unwrap();
    let file = allowed(&directory).join("casino.png");
    fs::write(&file, png(1)).unwrap();
    let replies = session(
        &directory,
        &[call(1, "bank_import", &json!({"path": file, "project": "pets"}))],
    );
    assert_eq!(replies, ["refusing casino.png: it is not a directory"]);
}

#[test]
fn a_damaged_blob_is_named_without_the_data_directory() {
    let directory = tempfile::tempdir().unwrap();
    let file = allowed(&directory).join("casino.png");
    fs::write(&file, png(1)).unwrap();
    session(
        &directory,
        &[call(
            1,
            "bank_add",
            &json!({"path": file, "project": "pets", "collection": "dice"}),
        )],
    );
    let blob = the_only_blob(&directory.path().join("bank"));
    fs::set_permissions(&blob, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&blob, png(2)).unwrap();
    let replies = session(
        &directory,
        &[call(1, "bank_get", &json!({"id": 1, "view": true}))],
    );
    let name = blob.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        replies,
        [format!(
            "{name} does not hold the bytes its name gives, it is refused"
        )]
    );
}
