use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, StatusCode, header::RETRY_AFTER};
use axum::response::IntoResponse;
use futures_util::stream::{self, StreamExt};
use imagebank_core::Bank;
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tower::ServiceExt;

use super::{MAX_WRITES, admit, router_with_timeout};

#[tokio::test]
async fn a_stalled_request_body_is_answered_408_by_the_deadline() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Arc::new(Bank::open(directory.path()).unwrap());
    let app = router_with_timeout(bank, Duration::from_millis(100));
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

#[tokio::test]
async fn a_write_past_the_four_slots_is_refused_503_with_retry_after() {
    let writes = Arc::new(Semaphore::new(MAX_WRITES));
    let mut slow_writes = Vec::new();
    for _ in 0..MAX_WRITES {
        slow_writes.push(Arc::clone(&writes).acquire_owned().await.unwrap());
    }
    let Err(refused) = admit(&writes).await else {
        panic!("a write past the four held slots must not be admitted");
    };
    let response = refused.into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers().get(RETRY_AFTER),
        Some(&HeaderValue::from_static("10"))
    );
    assert_eq!(slow_writes.len(), MAX_WRITES);
}
