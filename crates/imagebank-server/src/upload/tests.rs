use std::io;

use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Multipart};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use futures_util::stream;
use tokio::sync::mpsc::{self, Receiver};
use tokio::task;

use super::read_upload;
use crate::error::ApiError;
use crate::progress::{BodyBudget, PrepaidBytes, Prepayment};

const BOUNDARY: &str = "imagebank-stall";
const LIMIT: usize = 4 * 1024 * 1024;
const DECLARED: usize = 1024 * 1024;
const FRAME_BYTES: usize = 64 * 1024;
const SENT_FRAMES: usize = 9;

type Frame = Result<Bytes, io::Error>;

fn fed_body(frames: Receiver<Frame>) -> Body {
    Body::from_stream(stream::unfold(frames, |mut frames| async move {
        frames.recv().await.map(|frame| (frame, frames))
    }))
}

fn image_head() -> Bytes {
    Bytes::from(format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"stall.png\"\r\n\
         Content-Type: image/png\r\n\r\n"
    ))
}

#[tokio::test(start_paused = true)]
async fn a_stalled_image_part_gives_its_whole_charge_back() {
    let (frames, received) = mpsc::channel::<Frame>(1);
    let request = Request::post("/v1/entries")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(fed_body(received))
        .unwrap();
    let multipart = Multipart::from_request(request, &()).await.unwrap();
    let bodies = BodyBudget::limited_to(LIMIT);
    let prepayment = Prepayment::new(bodies.clone(), PrepaidBytes::default());
    let reading = task::spawn(read_upload(multipart, Some(DECLARED), Some(prepayment)));

    frames.send(Ok(image_head())).await.unwrap();
    for _ in 0..SENT_FRAMES {
        frames
            .send(Ok(Bytes::from(vec![0x5a; FRAME_BYTES])))
            .await
            .unwrap();
    }
    task::yield_now().await;
    assert!(
        bodies.available() < LIMIT,
        "the half-sent image part never reserved its buffer"
    );
    let stalled = reading.await.unwrap();

    let Err(error) = stalled else {
        panic!("a stalled image part must not be read as an upload");
    };
    assert!(matches!(error, ApiError::Stalled), "the stall ended as {error:?}");
    assert_eq!(error.into_response().status(), StatusCode::REQUEST_TIMEOUT);
    assert_eq!(bodies.available(), LIMIT, "a stalled upload left budget charged");
    drop(frames);
}
