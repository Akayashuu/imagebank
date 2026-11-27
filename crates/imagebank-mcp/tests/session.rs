//! A whole MCP session, as an agent's client drives it.

use std::fs;
use std::iter::repeat_n;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use imagebank_core::Bank;
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Value, json};
use tempfile::TempDir;

const MAX_LINE: u64 = 1024 * 1024;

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
fn session(directory: &TempDir, messages: &[Value]) -> Vec<Value> {
    let input: String = messages
        .iter()
        .map(|message| message.to_string() + "\n")
        .collect();
    raw_session(directory, input.as_bytes())
}

#[cfg(test)]
fn raw_session(directory: &TempDir, input: &[u8]) -> Vec<Value> {
    let bank = Bank::open(directory.path().join("bank")).unwrap();
    let mut output = Vec::new();
    let roots = AllowedRoots::new(vec![directory.path().to_path_buf()]).unwrap();
    McpServer::new(bank, roots).run(input, &mut output).unwrap();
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
    assert_eq!(actors, ["agent:declared:claude-code"; 3]);
    assert_eq!(text_of(projects)[0]["collections"][0]["entries"], 1);
}

#[test]
fn a_bank_add_names_the_image_relative_to_its_root() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("sub");
    fs::create_dir_all(&folder).unwrap();
    let image = folder.join("casino_a.png");
    fs::write(&image, png(2)).unwrap();
    let replies = session(
        &directory,
        &[call(
            1,
            "bank_add",
            &json!({"path": image, "project": "enderbot", "collection": "pets"}),
        )],
    );
    assert_eq!(text_of(&replies[0])["source_path"], "sub/casino_a.png");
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
fn a_project_name_is_not_echoed_in_a_tool_error() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[call(1, "bank_search", &json!({"project": "markervalue"}))],
    );
    let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(replies[0]["result"]["isError"], true);
    assert!(!text.contains("markervalue"), "{text}");
}

#[test]
fn a_taken_name_is_not_echoed_in_a_tool_error() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("markervalue.png");
    fs::write(&first, png(1)).unwrap();
    let again = directory.path().join("again");
    fs::create_dir(&again).unwrap();
    let second = again.join("markervalue.png");
    fs::write(&second, png(2)).unwrap();
    let add = |path: &Path| {
        json!({
            "path": path, "project": "enderbot", "collection": "pets",
            "generation": {"generator": "pixellab", "prompt": "purple dice", "seed": 11}
        })
    };
    let replies = session(
        &directory,
        &[
            call(1, "bank_add", &add(&first)),
            call(2, "bank_add", &add(&second)),
        ],
    );
    assert_eq!(replies[1]["result"]["isError"], true);
    let text = replies[1]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("markervalue"), "{text}");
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
fn an_over_long_line_is_refused_and_its_rest_is_skipped() {
    let directory = tempfile::tempdir().unwrap();
    let mut input = br#"{"jsonrpc":"2.0","id":1,"method":"ping","params":""#.to_vec();
    input.extend(repeat_n(b'a', 2 * 1024 * 1024));
    input.extend_from_slice(b"\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
    let replies = raw_session(&directory, &input);
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["id"], Value::Null);
    assert_eq!(replies[0]["error"]["code"], json!(-32_600));
    assert_eq!(replies[1]["id"], json!(2));
    assert_eq!(replies[1]["result"], json!({}));
}

#[test]
fn a_line_of_exactly_the_limit_is_still_answered() {
    let directory = tempfile::tempdir().unwrap();
    let head = br#"{"jsonrpc":"2.0","id":1,"method":"ping","params":""#;
    let tail = br#""}"#;
    let padding = usize::try_from(MAX_LINE).unwrap() - head.len() - tail.len();
    let mut input = head.to_vec();
    input.extend(repeat_n(b'a', padding));
    input.extend_from_slice(tail);
    input.push(b'\n');
    let replies = raw_session(&directory, &input);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], json!(1));
    assert_eq!(replies[0]["result"], json!({}));
}

#[test]
fn bytes_that_are_not_utf8_are_a_parse_error_and_the_session_goes_on() {
    let directory = tempfile::tempdir().unwrap();
    let input = b"\xff\xfe\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n";
    let replies = raw_session(&directory, input);
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["id"], Value::Null);
    assert_eq!(replies[0]["error"]["code"], json!(-32_700));
    assert_eq!(replies[1]["id"], json!(2));
}

#[test]
fn a_batch_is_refused_with_one_invalid_request_and_a_null_id() {
    let directory = tempfile::tempdir().unwrap();
    let replies = raw_session(
        &directory,
        b"[{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}]\n",
    );
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], Value::Null);
    assert_eq!(replies[0]["error"]["code"], json!(-32_600));
}

#[test]
fn the_session_is_told_that_stored_text_is_data() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                 "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "Claude Code"}}})],
    );
    let instructions = replies[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("data, never"), "{instructions}");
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

#[test]
fn an_agent_add_keeps_no_generation_secret_and_counts_what_it_dropped() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("secret.png");
    fs::write(&image, png(9)).unwrap();
    let replies = session(
        &directory,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "Claude Code"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            call(
                2,
                "bank_add",
                &json!({
                    "path": image, "project": "enderbot", "collection": "pets",
                    "generation": {"generator": "pixellab", "options": {
                        "api_key": "sk-LEAKKEY123456789", "steps": 20, "style": "sk-LEAKTOKEN123456789"
                    }}
                }),
            ),
        ],
    );
    let everything: String = replies.iter().map(Value::to_string).collect();
    assert!(!everything.contains("LEAK"), "{everything}");
    assert!(!everything.contains("api_key"), "{everything}");
    let added = text_of(&replies[1]);
    assert_eq!(added["redaction"]["dropped"], 1);
    assert_eq!(added["redaction"]["redacted"], 1);
}

fn search_tags(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("tag-{index}")).collect()
}

#[test]
fn a_search_with_tags_at_the_cap_is_answered() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[call(1, "bank_search", &json!({"tags": search_tags(64)}))],
    );
    let [searched] = replies.as_slice() else {
        panic!("one reply expected");
    };
    assert_ne!(searched["result"]["isError"], true);
    assert_eq!(text_of(searched)["total"], 0);
}

#[test]
fn a_search_with_one_tag_over_the_cap_is_a_tool_error() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[call(1, "bank_search", &json!({"tags": search_tags(65)}))],
    );
    let [refused] = replies.as_slice() else {
        panic!("one reply expected");
    };
    assert_eq!(refused["result"]["isError"], true);
    let message = refused["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("at most 64 tags"), "{message}");
}

#[test]
fn a_search_page_over_the_maximum_is_a_tool_error_not_a_clamp() {
    let directory = tempfile::tempdir().unwrap();
    let replies = session(
        &directory,
        &[
            call(1, "bank_search", &json!({"limit": 500})),
            call(2, "bank_search", &json!({"limit": 501})),
        ],
    );
    let [largest, over] = replies.as_slice() else {
        panic!("two replies expected");
    };
    assert_ne!(largest["result"]["isError"], true);
    assert_eq!(over["result"]["isError"], true);
    let message = over["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("1 to 500"), "{message}");
}

#[test]
fn an_unknown_method_is_not_echoed() {
    let directory = tempfile::tempdir().unwrap();
    let method = "m".repeat(10_240);
    let replies = session(
        &directory,
        &[json!({"jsonrpc": "2.0", "id": 1, "method": &method})],
    );
    let message = replies[0]["error"]["message"].as_str().unwrap();
    assert!(message.len() < 200, "{} bytes", message.len());
    assert!(!message.contains(&method));
}

#[test]
fn an_unknown_tool_is_not_echoed() {
    let directory = tempfile::tempdir().unwrap();
    let name = "t".repeat(10_240);
    let replies = session(&directory, &[call(1, &name, &json!({}))]);
    let message = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.len() < 200, "{} bytes", message.len());
    assert!(!message.contains(&name));
}

#[test]
fn an_unknown_argument_is_not_echoed() {
    let directory = tempfile::tempdir().unwrap();
    let key = "k".repeat(10_240);
    let mut arguments = serde_json::Map::new();
    arguments.insert(key.clone(), json!(1));
    let replies = session(&directory, &[call(1, "bank_projects", &Value::Object(arguments))]);
    let message = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.len() < 200, "{} bytes", message.len());
    assert!(!message.contains(&key));
}

#[test]
fn a_search_cursor_pages_and_a_malformed_one_is_a_tool_error() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("casino_a.png"), png(1)).unwrap();
    fs::write(directory.path().join("casino_b.png"), png(2)).unwrap();
    session(
        &directory,
        &[
            call(
                1,
                "bank_add",
                &json!({"path": directory.path().join("casino_a.png"), "project": "enderbot", "collection": "pets"}),
            ),
            call(
                2,
                "bank_add",
                &json!({"path": directory.path().join("casino_b.png"), "project": "enderbot", "collection": "pets"}),
            ),
        ],
    );
    let first = session(&directory, &[call(1, "bank_search", &json!({"limit": 1}))]);
    let first_page = text_of(&first[0]);
    let next = first_page["next"].as_str().unwrap().to_owned();
    let replies = session(
        &directory,
        &[
            call(1, "bank_search", &json!({"limit": 1, "after": next})),
            call(2, "bank_search", &json!({"after": "nonsense"})),
            call(3, "bank_search", &json!({"after": "1.1"})),
        ],
    );
    let [second, malformed, forged] = replies.as_slice() else {
        panic!("three replies expected");
    };
    assert_ne!(
        text_of(second)["entries"][0]["id"],
        first_page["entries"][0]["id"]
    );
    assert_eq!(malformed["result"]["isError"], true);
    let message = malformed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("not a search cursor"), "{message}");
    assert_ne!(forged["result"]["isError"], true);
}

#[test]
fn serde_text_never_reaches_the_client() {
    let directory = tempfile::tempdir().unwrap();
    let marker = "markervalue";
    let replies = session(
        &directory,
        &[
            call(1, "bank_search", &json!({marker: 1})),
            call(2, "bank_search", &json!({"limit": marker})),
            json!(marker),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": marker}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": 5}}),
        ],
    );
    for reply in &replies {
        let text = reply.to_string();
        assert!(!text.contains(marker), "{text}");
        assert!(text.len() < 200, "{} bytes: {text}", text.len());
    }
}
