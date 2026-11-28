use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::Request;
use axum::response::Response;
use futures_util::stream;
use imagebank_core::Bank;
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
