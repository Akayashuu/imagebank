//! The annotate tool, through a whole MCP session.

use std::fs;

use serde_json::json;

#[path = "support/png.rs"]
mod png;
#[path = "support/session.rs"]
mod support;

use png::png;
use support::{call, session, text_of};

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
fn a_note_if_empty_is_written_once_and_refused_beside_a_note() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("casino_c.png");
    fs::write(&image, png(3)).unwrap();
    let replies = session(
        &directory,
        &[
            call(
                1,
                "bank_add",
                &json!({"path": image, "project": "enderbot", "collection": "pets"}),
            ),
            call(2, "bank_annotate", &json!({"id": 1, "note_if_empty": "first"})),
            call(3, "bank_annotate", &json!({"id": 1, "note_if_empty": "second"})),
            call(
                4,
                "bank_annotate",
                &json!({"id": 1, "note": "third", "note_if_empty": "fourth"}),
            ),
            call(5, "bank_get", &json!({"id": 1})),
        ],
    );
    let [_, written, kept, refused, fetched] = replies.as_slice() else {
        panic!("five replies expected");
    };
    assert_eq!(text_of(written)["note"], "first");
    assert_eq!(text_of(kept)["note"], "first");
    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(text_of(fetched)["annotation"]["note"], "first");
}
