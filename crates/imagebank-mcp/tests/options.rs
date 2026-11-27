//! The generation options the MCP `bank_add` tool holds to their caps.

use std::fs;

use imagebank_core::{Bank, MAX_OPTIONS_BYTES, MAX_OPTIONS_DEPTH};
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Map, Value, json};
use tempfile::TempDir;

#[path = "support/png.rs"]
mod png;

use png::png;

#[cfg(test)]
fn options_of_bytes(bytes: usize) -> Map<String, Value> {
    const OVERHEAD: usize = r#"{"description":""}"#.len();
    Map::from_iter([(
        "description".to_owned(),
        Value::from(
            "o ".repeat(bytes)
                .chars()
                .take(bytes.saturating_sub(OVERHEAD))
                .collect::<String>(),
        ),
    )])
}

#[cfg(test)]
fn nested(levels: usize) -> Value {
    (1..levels).fold(Value::Array(Vec::new()), |inner, _| Value::Array(vec![inner]))
}

#[cfg(test)]
fn add_with_options(options: &Map<String, Value>) -> Value {
    let base = TempDir::new().unwrap();
    let allowed = base.path().join("allowed");
    fs::create_dir(&allowed).unwrap();
    let image = allowed.join("pet.png");
    fs::write(&image, png(1)).unwrap();
    let bank = Bank::open(base.path().join("bank")).unwrap();
    let roots = AllowedRoots::new(vec![allowed]).unwrap();
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "bank_add", "arguments": {
            "path": image,
            "project": "enderbot",
            "collection": "pets",
            "generation": {"generator": "pixellab", "options": options},
        }}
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
fn message_of(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

#[test]
fn options_at_the_byte_cap_are_admitted() {
    let result = add_with_options(&options_of_bytes(MAX_OPTIONS_BYTES));
    assert_ne!(result["isError"], json!(true), "{result}");
}

#[test]
fn options_one_byte_over_the_byte_cap_are_a_tool_error() {
    let result = add_with_options(&options_of_bytes(MAX_OPTIONS_BYTES + 1));
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(
        message_of(&result).contains("options holds at most 16384 bytes"),
        "{result}"
    );
}

#[test]
fn options_nested_at_the_depth_cap_are_admitted() {
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH - 1))]);
    let result = add_with_options(&options);
    assert_ne!(result["isError"], json!(true), "{result}");
}

#[test]
fn options_nested_one_level_past_the_depth_cap_are_a_tool_error() {
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH))]);
    let result = add_with_options(&options);
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(
        message_of(&result).contains("generation options nest at most 8 levels deep"),
        "{result}"
    );
}
