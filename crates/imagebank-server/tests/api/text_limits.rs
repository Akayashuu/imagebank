use super::support::*;

fn entry_with_prompt(prompt: String) -> serde_json::Value {
    serde_json::json!({
        "project": "enderbot",
        "collection": "pets",
        "generation": {"generator": "pixellab", "prompt": prompt},
    })
}

#[tokio::test]
async fn a_prompt_at_the_cap_is_stored() {
    let (_directory, app) = app();
    let request = upload(&png(1), "cap.png", &entry_with_prompt("p".repeat(65_536)));
    let (status, _body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_prompt_one_byte_over_the_cap_is_a_bad_request() {
    let (_directory, app) = app();
    let request = upload(&png(2), "over.png", &entry_with_prompt("p".repeat(65_537)));
    let (status, body) = json_of(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("prompt holds at most 65536 bytes"), "{message}");
}
