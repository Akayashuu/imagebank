//! A batch imported through MCP and through the CLI labels each image with the same source.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use imagebank_core::{Actor, Bank, ImportOptions, SearchQuery};
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Value, json};
use tempfile::TempDir;

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 16, 0, 0, 0, 16, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[cfg(test)]
fn mcp_import(base: &Path, allowed: &Path, folder: &Path) -> Value {
    let bank = Bank::open(base.join("bank")).unwrap();
    let roots = AllowedRoots::new(vec![allowed.to_path_buf()]).unwrap();
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "bank_import", "arguments": {"path": folder, "project": "enderbot"}}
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
fn report_of(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[cfg(test)]
fn cli_import(base: &Path, folder: &Path) -> imagebank_core::ImportReport {
    let bank = Bank::open(base.join("bank")).unwrap();
    let options = ImportOptions {
        project: "enderbot".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "owner".parse().unwrap();
    bank.import(folder, &options, &actor).unwrap()
}

#[cfg(test)]
fn source_labels(base: &Path) -> BTreeSet<Option<String>> {
    let bank = Bank::open(base.join("bank")).unwrap();
    bank.search(&SearchQuery::default())
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.source_path)
        .collect()
}

#[test]
fn a_folder_imported_twice_through_mcp_and_once_through_the_cli_keeps_one_label_per_image() {
    let base = TempDir::new().unwrap();
    let allowed: PathBuf = base.path().join("allowed");
    let folder = allowed.join("pets");
    let shoot = folder.join("shoot");
    fs::create_dir_all(&shoot).unwrap();
    fs::write(shoot.join("frame_a.png"), png(1)).unwrap();
    fs::write(shoot.join("frame_b.png"), png(2)).unwrap();

    let first = report_of(&mcp_import(base.path(), &allowed, &folder));
    assert_eq!(first["added"], json!(2), "{first}");
    let second = report_of(&mcp_import(base.path(), &allowed, &folder));
    assert_eq!(second["added"], json!(0), "{second}");
    assert_eq!(second["skipped"], json!(2), "{second}");
    let cli = cli_import(base.path(), &folder);
    assert_eq!(cli.added, 0);
    assert_eq!(cli.skipped, 2);

    let expected: BTreeSet<Option<String>> = [
        Some("shoot/frame_a.png".to_owned()),
        Some("shoot/frame_b.png".to_owned()),
    ]
    .into_iter()
    .collect();
    assert_eq!(source_labels(base.path()), expected);
}
