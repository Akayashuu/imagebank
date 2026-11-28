use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use futures_util::stream;
use imagebank_core::Bank;
use imagebank_test_support::TestPng;
use tempfile::TempDir;
use tokio::sync::mpsc::{self, Sender};
use tokio::task::{self, JoinHandle};
use tower::ServiceExt;

use super::super::router_with_limits;
use crate::progress::{BodyBudget, MAX_IN_FLIGHT_BODY_BYTES};

const BOUNDARY: &str = "imagebank-budget";
const FRAME_BYTES: usize = 64 * 1024;
const DECLARED: usize = 1024 * 1024;
const SHORT_IMAGE: usize = 600 * 1024;
const FOLLOWING_PART: usize = 300 * 1024;
const DRAIN_ROUNDS: usize = 10_000;

type Frame = Result<Bytes, io::Error>;

struct FedServer {
    _directory: TempDir,
    bodies: BodyBudget,
    frames: Sender<Frame>,
    answer: JoinHandle<Response>,
}

impl FedServer {
    fn start(declared: usize, limit: usize) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let bank = Arc::new(Bank::open(directory.path()).unwrap());
        let bodies = BodyBudget::limited_to(limit);
        let app = router_with_limits(bank, Duration::from_secs(30), bodies.clone());
        let (frames, received) = mpsc::channel::<Frame>(1);
        let body = Body::from_stream(stream::unfold(received, |mut received| async move {
            received.recv().await.map(|frame| (frame, received))
        }));
        let request = Request::post("/v1/entries")
            .header("host", "localhost")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .header("content-length", declared.to_string())
            .header("x-imagebank-client", "budget-test")
            .body(body)
            .unwrap();
        let answer = task::spawn(async move { app.oneshot(request).await.unwrap() });
        Self {
            _directory: directory,
            bodies,
            frames,
            answer,
        }
    }

    async fn send_all(&self, body: &[u8]) {
        for frame in body.chunks(FRAME_BYTES) {
            self.frames.send(Ok(Bytes::copy_from_slice(frame))).await.unwrap();
        }
        for _ in 0..DRAIN_ROUNDS {
            if self.frames.capacity() == self.frames.max_capacity() {
                break;
            }
            task::yield_now().await;
        }
        for _ in 0..DRAIN_ROUNDS {
            task::yield_now().await;
        }
    }

    async fn answered(self) -> (Response, BodyBudget) {
        drop(self.frames);
        (self.answer.await.unwrap(), self.bodies)
    }

    fn charged(&self, limit: usize) -> usize {
        limit.checked_sub(self.bodies.available()).unwrap()
    }
}

fn part_head(name: &str) -> Vec<u8> {
    let file = if name == "image" {
        "; filename=\"budget.png\"\r\nContent-Type: image/png"
    } else {
        ""
    };
    format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\r\n").into_bytes()
}

fn part_tail() -> Vec<u8> {
    b"\r\n".to_vec()
}

fn padded_entry(length: usize) -> Vec<u8> {
    let mut entry = br#"{"project":"enderbot","collection":"pets"}"#.to_vec();
    entry.resize(length, b' ');
    entry
}

fn short_image_then(following: &str) -> Vec<u8> {
    let mut body = part_head("image");
    body.extend(vec![0x5a; SHORT_IMAGE]);
    body.extend(part_tail());
    body.extend(part_head(following));
    body.extend(padded_entry(FOLLOWING_PART));
    body
}

async fn stalled_commit_against_charge(following: &str) -> (usize, usize) {
    let server = FedServer::start(DECLARED, MAX_IN_FLIGHT_BODY_BYTES);
    server.send_all(&short_image_then(following)).await;
    let committed = DECLARED + FOLLOWING_PART;
    let charged = server.charged(MAX_IN_FLIGHT_BODY_BYTES);
    server.answer.abort();
    (committed, charged)
}

#[tokio::test]
async fn an_entry_after_a_short_image_is_charged_beside_the_reserved_buffer() {
    let (committed, charged) = stalled_commit_against_charge("entry").await;
    assert!(
        committed <= charged,
        "the stalled upload commits {committed} bytes but only {charged} are charged"
    );
}

#[tokio::test]
async fn a_second_image_after_a_short_one_is_charged_beside_the_reserved_buffer() {
    let (committed, charged) = stalled_commit_against_charge("image").await;
    assert!(
        committed <= charged,
        "the stalled upload commits {committed} bytes but only {charged} are charged"
    );
}

const PADDED_PNG: usize = 600 * 1024;
const ENTRY: &str = r#"{"project":"enderbot","collection":"pets"}"#;

fn padded_png(length: usize) -> Vec<u8> {
    let mut text = b"Comment\0".to_vec();
    text.extend(vec![b'x'; length]);
    TestPng::new(24, 12).block(*b"tEXt", &text).finish()
}

fn upload_body(entry: &str) -> Vec<u8> {
    let mut body = part_head("image");
    body.extend(padded_png(PADDED_PNG));
    body.extend(part_tail());
    body.extend(part_head("entry"));
    body.extend(entry.as_bytes());
    body.extend(part_tail());
    body.extend(format!("--{BOUNDARY}--\r\n").into_bytes());
    body
}

async fn budget_left_after(
    body: &[u8],
    declared: usize,
    limit: usize,
    failure: Option<Frame>,
) -> (StatusCode, usize) {
    let server = FedServer::start(declared, limit);
    server.send_all(body).await;
    if let Some(failure) = failure {
        server.frames.send(failure).await.unwrap();
    }
    let (response, bodies) = server.answered().await;
    (response.status(), bodies.available())
}

#[tokio::test]
async fn a_completed_upload_gives_its_whole_charge_back() {
    let body = upload_body(ENTRY);
    let (status, left) = budget_left_after(&body, body.len(), MAX_IN_FLIGHT_BODY_BYTES, None).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        left, MAX_IN_FLIGHT_BODY_BYTES,
        "a completed upload left budget charged"
    );
}

#[tokio::test]
async fn a_body_ending_before_its_closing_boundary_gives_its_whole_charge_back() {
    let body = upload_body(ENTRY);
    let cut = body.len().checked_sub(BOUNDARY.len()).unwrap();
    let (status, left) = budget_left_after(&body[..cut], body.len(), MAX_IN_FLIGHT_BODY_BYTES, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        left, MAX_IN_FLIGHT_BODY_BYTES,
        "an upload ending early left budget charged"
    );
}

#[tokio::test]
async fn a_malformed_entry_gives_its_whole_charge_back() {
    let body = upload_body("{not json");
    let (status, left) = budget_left_after(&body, body.len(), MAX_IN_FLIGHT_BODY_BYTES, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        left, MAX_IN_FLIGHT_BODY_BYTES,
        "a refused entry left budget charged"
    );
}

#[tokio::test]
async fn a_client_disconnecting_mid_image_gives_its_whole_charge_back() {
    let body = upload_body(ENTRY);
    let half = body.len() * 3 / 4;
    let reset = Err(io::Error::from(io::ErrorKind::ConnectionReset));
    let (status, left) =
        budget_left_after(&body[..half], body.len(), MAX_IN_FLIGHT_BODY_BYTES, Some(reset)).await;
    assert!(status.is_client_error(), "a reset body was answered {status}");
    assert_eq!(
        left, MAX_IN_FLIGHT_BODY_BYTES,
        "a disconnected upload left budget charged"
    );
}

#[tokio::test]
async fn an_upload_whose_prepay_is_refused_gives_its_whole_charge_back() {
    let body = upload_body(ENTRY);
    let declared = body.len() * 3 / 2;
    let limit = body.len() * 5 / 4;
    let (_status, left) = budget_left_after(&body, declared, limit, None).await;
    assert_eq!(left, limit, "an upload refused its prepay left budget charged");
}

#[tokio::test(start_paused = true)]
async fn a_body_cut_by_pacing_for_silence_gives_its_whole_charge_back() {
    let body = upload_body(ENTRY);
    let half = body.len() / 2;
    let mut server = FedServer::start(body.len(), MAX_IN_FLIGHT_BODY_BYTES);
    server.send_all(&body[..half]).await;
    assert!(
        server.charged(MAX_IN_FLIGHT_BODY_BYTES) > 0,
        "the half-sent body was never charged"
    );

    let response = (&mut server.answer).await.unwrap();

    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
    assert_eq!(
        server.bodies.available(),
        MAX_IN_FLIGHT_BODY_BYTES,
        "a body cut for silence left budget charged"
    );
    drop(server.frames);
}
