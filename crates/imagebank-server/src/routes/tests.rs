use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use futures_util::stream::{self, StreamExt};
use imagebank_core::Bank;
use tokio::time::timeout;
use tower::ServiceExt;

use super::with_timeout;

#[tokio::test]
async fn a_stalled_request_body_is_answered_408_by_the_deadline() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Arc::new(Bank::open(directory.path()).unwrap());
    let app = with_timeout(bank, Duration::from_millis(100));
    let head = stream::once(async { Ok::<_, io::Error>(b"{\"status\":".to_vec()) });
    let stalled = Body::from_stream(head.chain(stream::pending()));
    let request = Request::builder()
        .method(Method::PATCH)
        .uri("/v1/entries/1/annotation")
        .header("host", "localhost")
        .header("x-imagebank-client", "test")
        .header("content-type", "application/json")
        .body(stalled)
        .unwrap();

    let response = timeout(Duration::from_secs(5), app.oneshot(request))
        .await
        .expect("a stalled request must be answered once the deadline passes")
        .unwrap();
    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
}
