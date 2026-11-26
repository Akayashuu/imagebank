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
    let text = String::from_utf8_lossy(bytes);
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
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
