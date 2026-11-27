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
