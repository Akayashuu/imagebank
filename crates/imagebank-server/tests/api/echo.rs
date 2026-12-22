use super::support::*;

const MARKER: &str = "markervalue";

#[cfg(test)]
fn json_post(uri: &str, body: String) -> Request<Body> {
    Request::post(uri)
        .header("host", HOST)
        .header("content-type", "application/json")
        .header("x-imagebank-actor", "agent:test")
        .header(CLIENT, "test-client")
        .body(Body::from(body))
        .unwrap()
}

fn assert_quiet(status: StatusCode, bytes: &[u8]) {
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{}",
        String::from_utf8_lossy(bytes)
    );
    assert_no_echo(bytes);
}

fn assert_no_echo(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    assert!(!text.contains(MARKER), "{text}");
    assert!(bytes.len() < 200, "{} bytes: {text}", bytes.len());
}

#[tokio::test]
async fn a_body_that_does_not_fit_is_answered_without_its_text() {
    let (_directory, app) = app();
    let requests = [
        json_post("/v1/projects", format!("\"{MARKER}\"")),
        json_post("/v1/projects", format!("{{\"{MARKER}\": 1}}")),
        upload(&png(1), "casino_a.png", &json!(MARKER)),
    ];
    for request in requests {
        let (status, bytes) = send(&app, request).await;
        assert_quiet(status, &bytes);
    }
}

#[tokio::test]
async fn a_body_that_does_not_fit_names_the_published_field_at_fault() {
    let (_directory, app) = app();
    let entry = |extra: Value| {
        let mut entry = json!({"project": "enderbot", "collection": "pets"});
        entry
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        upload(&png(1), "casino_a.png", &entry)
    };
    let requests = [
        (
            json_post("/v1/projects", format!("{{\"name\": \"{MARKER} \"}}")),
            " at `name`",
        ),
        (
            entry(json!({"annotation": {"tags_add": ["casino", MARKER, "No Slug"]}})),
            " at `annotation.tags_add[2]`",
        ),
        (
            entry(json!({"generation": {"generator": "pixellab", "seed": MARKER}})),
            " at `generation.seed`",
        ),
        (entry(json!({"annotation": {MARKER: 1}})), " at `annotation`"),
        (entry(json!({MARKER: {"rating": 9}})), ""),
    ];
    for (request, field) in requests {
        let (status, bytes) = send(&app, request).await;
        assert_quiet(status, &bytes);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["error"]["message"],
            format!("the body does not fit the request{field}")
        );
    }
}

#[tokio::test]
async fn an_entry_part_followed_by_more_text_is_refused() {
    let (_directory, app) = app();
    let whole = json!({"project": "enderbot", "collection": "pets"}).to_string();
    let (status, bytes) = send(
        &app,
        upload(&png(1), "casino_a.png", &format!("{whole} {MARKER}")),
    )
    .await;
    assert_quiet(status, &bytes);
}

#[tokio::test]
async fn a_bad_entry_id_is_answered_without_its_text() {
    let (_directory, app) = app();
    let annotate = Request::patch(format!("/v1/entries/{MARKER}/annotation"))
        .header("host", HOST)
        .header("content-type", "application/json")
        .header("x-imagebank-actor", "agent:test")
        .header(CLIENT, "test-client")
        .body(Body::from("{}"))
        .unwrap();
    let requests = [
        get(&format!("/v1/entries/{MARKER}")),
        get(&format!("/v1/entries/{MARKER}/history")),
        annotate,
    ];
    for request in requests {
        let (status, bytes) = send(&app, request).await;
        assert_quiet(status, &bytes);
    }
}

#[tokio::test]
async fn a_marker_in_any_path_or_query_is_answered_without_its_text() {
    let (_directory, app) = app();
    let requests = [
        get(&format!("/v1/projects/{MARKER}/collections")),
        get(&format!("/v1/images/{MARKER}")),
        get(&format!("/v1/entries?status={MARKER}")),
        get(&format!("/v1/entries?limit={MARKER}")),
        get(&format!("/v1/entries?project={MARKER}")),
        get(&format!("/v1/entries?after={MARKER}")),
        get(&format!("/v1/entries?{MARKER}=1")),
    ];
    for request in requests {
        let (status, bytes) = send(&app, request).await;
        assert!(status.is_client_error(), "{status}");
        assert_no_echo(&bytes);
    }
}

#[tokio::test]
async fn a_marker_in_a_taken_name_is_answered_without_its_text() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    json_of(&app, upload(&png(6), "markervalue.png", &entry)).await;
    let (status, bytes) = send(&app, upload(&png(7), "markervalue.png", &entry)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_no_echo(&bytes);
}
