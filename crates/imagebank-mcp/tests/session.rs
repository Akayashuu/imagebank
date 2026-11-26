//! A whole MCP session, as an agent's client drives it.

use std::fs;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use imagebank_core::Bank;
use imagebank_mcp::McpServer;
use serde_json::{Value, json};
use tempfile::TempDir;

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 16, 0, 0, 0, 16, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
fn session(directory: &TempDir, messages: &[Value]) -> Vec<Value> {
    let bank = Bank::open(directory.path().join("bank")).unwrap();
    let input: String = messages
        .iter()
        .map(|message| message.to_string() + "\n")
        .collect();
    let mut output = Vec::new();
    McpServer::new(bank).run(input.as_bytes(), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[cfg(test)]
fn call(id: u64, name: &str, arguments: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

#[cfg(test)]
fn text_of(reply: &Value) -> Value {
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn an_agent_adds_looks_at_and_reviews_an_image() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("casino_a.png");
    fs::write(&image, png(1)).unwrap();
    let replies = session(
        &directory,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "Claude Code"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            call(
                3,
                "bank_add",
                &json!({
                    "path": image, "project": "enderbot", "collection": "pets",
                    "generation": {"generator": "pixellab", "prompt": "purple dice", "seed": 11}
                }),
            ),
            call(4, "bank_get", &json!({"id": 1, "view": true})),
            call(
                5,
                "bank_annotate",
                &json!({"id": 1, "status": "keep", "note": "clean silhouette"}),
            ),
            call(6, "bank_history", &json!({"id": 1})),
            call(7, "bank_projects", &json!({})),
        ],
    );
    assert_eq!(replies.len(), 7);
    let [initialize, list, added, viewed, annotated, history, projects] = replies.as_slice() else {
        panic!("seven replies expected");
    };
    assert_eq!(initialize["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 7);
    assert_eq!(text_of(added)["name"], "casino_a");
    assert_eq!(viewed["result"]["content"][1]["mimeType"], "image/png");
    let shown = STANDARD
        .decode(viewed["result"]["content"][1]["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(shown, png(1));
    assert_eq!(text_of(annotated)["status"], "keep");
    let rows = text_of(history);
    let actors: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["actor"].as_str().unwrap())
        .collect();
    assert_eq!(actors, ["agent:claude-code"; 3]);
    assert_eq!(text_of(projects)[0]["collections"][0]["entries"], 1);
}

#[test]
fn mistakes_are_answered_never_fatal() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[
            json!("not an object"),
            json!({"jsonrpc": "2.0", "id": 1, "method": "resources/list"}),
            call(2, "bank_search", &json!({"colour": "red"})),
            call(3, "bank_get", &json!({"id": 9})),
            call(4, "bank_teleport", &json!({})),
            json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
        ],
    );
    let codes: Vec<&Value> = replies
        .iter()
        .take(2)
        .map(|reply| &reply["error"]["code"])
        .collect();
    assert_eq!(codes, [&json!(-32_600), &json!(-32_601)]);
    for reply in replies.iter().skip(2).take(3) {
        assert_eq!(reply["result"]["isError"], true);
    }
    let not_found = replies[3]["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(not_found, "entry 9 does not exist");
    assert_eq!(replies[5]["result"], json!({}));
}

#[test]
fn a_null_id_is_an_invalid_request_answered_with_a_null_id() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[json!({"jsonrpc": "2.0", "id": null, "method": "ping"})],
    );
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], Value::Null);
    assert_eq!(replies[0]["error"]["code"], json!(-32_600));
}

#[test]
fn an_annotate_over_the_tag_cap_is_a_tool_error_that_writes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("casino_b.png");
    fs::write(&image, png(2)).unwrap();
    let tags: Vec<String> = (0..257).map(|index| format!("tag-{index}")).collect();
    let replies = session(
        &directory,
        &[
            call(
                1,
                "bank_add",
                &json!({"path": image, "project": "enderbot", "collection": "pets"}),
            ),
            call(2, "bank_annotate", &json!({"id": 1, "tags_add": tags})),
            call(3, "bank_get", &json!({"id": 1})),
        ],
    );
    let [added, refused, fetched] = replies.as_slice() else {
        panic!("three replies expected");
    };
    assert_eq!(text_of(added)["name"], "casino_b");
    assert_eq!(refused["result"]["isError"], true);
    let message = refused["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("at most 256"), "{message}");
    assert_eq!(text_of(fetched)["annotation"]["tags"], json!([]));
}
