use std::fs::File;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, StatusCode, header::RETRY_AFTER};
use axum::response::IntoResponse;
use futures_util::stream::{self, StreamExt};
use imagebank_core::Bank;
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};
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

const BOUNDARY: &str = "imagebank-deadline";

fn slow_upload() -> Request<Body> {
    let entry = r#"{"project":"enderbot","collection":"pets"}"#;
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{entry}\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"slow.png\"\r\n\
         Content-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&tiny_png());
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    Request::post("/v1/entries")
        .header("host", "localhost")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("x-imagebank-client", "test-client")
        .body(Body::from(body))
        .unwrap()
}

fn tiny_png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(png_chunk(*b"IHDR", &[0, 0, 0, 24, 0, 0, 0, 12, 8, 6, 0, 0, 0]));
    bytes.extend(png_chunk(*b"IDAT", &[1]));
    bytes.extend(png_chunk(*b"IEND", &[]));
    bytes
}

fn png_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&kind, data).to_be_bytes());
    bytes
}

#[tokio::test]
async fn an_add_outlasting_the_budget_answers_its_own_outcome_never_408() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Arc::new(Bank::open(directory.path()).unwrap());
    let app = router_with_timeout(bank, Duration::from_millis(500));
    let gate = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(directory.path().join("gc.lock"))
        .unwrap();
    gate.lock().unwrap();
    let slow_add = tokio::spawn({
        let app = app.clone();
        async move { app.oneshot(slow_upload()).await.unwrap() }
    });
    sleep(Duration::from_millis(1500)).await;
    drop(gate);

    let response = timeout(Duration::from_secs(20), slow_add)
        .await
        .expect("the add is answered once its write finishes")
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
}

fn crc32(kind: &[u8], data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in kind.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

mod budget;
