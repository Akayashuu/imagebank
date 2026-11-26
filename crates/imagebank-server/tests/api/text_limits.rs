use super::support::*;
use imagebank_core::{MAX_OPTIONS_BYTES, MAX_OPTIONS_DEPTH};
use serde_json::Map;

fn entry_with_prompt(prompt: &str) -> Value {
    json!({
        "project": "enderbot",
        "collection": "pets",
        "generation": {"generator": "pixellab", "prompt": prompt},
    })
}

#[tokio::test]
async fn a_prompt_at_the_cap_is_stored() {
    let (_directory, app) = app();
    let request = upload(&png(1), "cap.png", &entry_with_prompt(&"p".repeat(65_536)));
    let (status, _body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_prompt_one_byte_over_the_cap_is_a_bad_request() {
    let (_directory, app) = app();
    let request = upload(&png(2), "over.png", &entry_with_prompt(&"p".repeat(65_537)));
    let (status, body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("prompt holds at most 65536 bytes"), "{message}");
}

#[cfg(test)]
fn entry_with_options(options: &Map<String, Value>) -> Value {
    json!({
        "project": "enderbot",
        "collection": "pets",
        "generation": {"generator": "pixellab", "options": options},
    })
}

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

#[tokio::test]
async fn options_at_the_byte_cap_are_stored() {
    let (_directory, app) = app();
    let request = upload(
        &png(3),
        "options-cap.png",
        &entry_with_options(&options_of_bytes(MAX_OPTIONS_BYTES)),
    );
    let (status, _body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn options_one_byte_over_the_cap_are_a_bad_request() {
    let (_directory, app) = app();
    let request = upload(
        &png(4),
        "options-over.png",
        &entry_with_options(&options_of_bytes(MAX_OPTIONS_BYTES + 1)),
    );
    let (status, body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("options holds at most 16384 bytes"), "{message}");
}

#[tokio::test]
async fn options_nested_at_the_depth_cap_are_stored() {
    let (_directory, app) = app();
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH - 1))]);
    let request = upload(&png(5), "depth-cap.png", &entry_with_options(&options));
    let (status, _body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn options_nested_one_level_past_the_depth_cap_are_a_bad_request() {
    let (_directory, app) = app();
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH))]);
    let request = upload(&png(6), "depth-over.png", &entry_with_options(&options));
    let (status, body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("generation options nest at most 8 levels deep"),
        "{message}"
    );
}
