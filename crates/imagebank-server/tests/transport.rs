//! The connection layer: a stalled header is closed, and connections are capped.

use std::future::pending;
use std::iter::repeat_n;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use imagebank_core::{Actor, AnnotationChange, Bank, NewEntry, Origin};
use imagebank_server::{bind, make_private, serve};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};

const CONNECTION_CAP: usize = 256;
const RESERVED_CONNECTIONS: usize = 8;
const HEALTH_BOUND: Duration = Duration::from_secs(3);
const PATCH_START: &[u8] = b"PATCH /v1/entries/1/annotation HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: application/json\r\nContent-Length: 4000\r\n\r\n{";
const CLOSE_BOUND: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_secs(1);
const IDLE_BOUND: Duration = Duration::from_secs(15);
const STALL_BOUND: Duration = Duration::from_secs(45);
const PROGRESS_BOUND: Duration = Duration::from_secs(20);
const STALL_CUT_BOUND: Duration = Duration::from_secs(4);
const WRITE_SLOTS: usize = 4;
const TRICKLE_STEPS: usize = 20;
const SLOT_TRICKLE_STEPS: usize = 120;
const SLOT_TRICKLE_CHUNK: usize = 2 * 1024;
const IMAGE_STREAM_CAP: usize = 128;
const LARGE_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const TIGHT_ADD_BOUND: Duration = Duration::from_secs(3);
const HELD_BODY_BYTES: usize = 30 * 1024 * 1024;
const OVERFLOW_BODY_BYTES: usize = 39 * 1024 * 1024;

#[cfg(test)]
async fn start() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    start_with(directory, bank).await
}

#[cfg(test)]
async fn start_with(directory: TempDir, bank: Bank) -> (TempDir, PathBuf) {
    make_private(directory.path()).unwrap();
    let path = directory.path().join("imagebank.sock");
    let listener = bind(&path).await.unwrap();
    tokio::spawn(serve(listener, bank, pending()));
    (directory, path)
}

#[cfg(test)]
fn health_request() -> Vec<u8> {
    b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".to_vec()
}

#[cfg(test)]
async fn read_to_end(stream: &mut UnixStream) -> Vec<u8> {
    let mut received = Vec::new();
    stream.read_to_end(&mut received).await.unwrap();
    received
}

#[tokio::test]
async fn a_stalled_header_is_closed_within_the_bound() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\nX-A:")
        .await
        .unwrap();
    let started = Instant::now();
    let received = timeout(CLOSE_BOUND, read_to_end(&mut stream))
        .await
        .expect("the server must close a stalled header");
    assert!(received.is_empty(), "no reply is owed to a half header");
    assert!(started.elapsed() < CLOSE_BOUND);
}

#[tokio::test]
async fn connections_past_the_cap_wait_until_one_closes() {
    let (_directory, path) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP + RESERVED_CONNECTIONS);
    for _ in 0..CONNECTION_CAP + RESERVED_CONNECTIONS {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut waiting = UnixStream::connect(&path).await.unwrap();
    waiting.write_all(&health_request()).await.unwrap();
    let mut first = [0_u8; 1];
    assert!(
        timeout(PROBE_WAIT, waiting.read(&mut first)).await.is_err(),
        "a connection past the cap and the reserved slots must not be served while the others hold them"
    );
    drop(held);
    let answer = timeout(CLOSE_BOUND, read_to_end(&mut waiting))
        .await
        .expect("the waiting connection is served once slots free up");
    assert!(answer.starts_with(b"HTTP/1.1 200"));
}

#[tokio::test]
async fn a_full_pool_of_trickling_bodies_still_answers_health_within_the_bound() {
    let (_directory, path) = start().await;
    let mut trickles = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(PATCH_START).await.unwrap();
        trickles.push(tokio::spawn(async move {
            for _ in 0..TRICKLE_STEPS {
                sleep(Duration::from_secs(20)).await;
                if stream.write_all(b" ").await.is_err() {
                    break;
                }
            }
        }));
    }
    sleep(Duration::from_millis(500)).await;
    let mut health = UnixStream::connect(&path).await.unwrap();
    health.write_all(&health_request()).await.unwrap();
    let answer = timeout(HEALTH_BOUND, read_to_end(&mut health))
        .await
        .expect("health is answered while the general pool is full of trickling bodies");
    assert!(answer.starts_with(b"HTTP/1.1 200"));
    for trickle in trickles {
        trickle.abort();
    }
}

#[tokio::test]
async fn a_request_other_than_health_on_a_reserved_slot_is_refused_503() {
    let (_directory, path) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut refused = UnixStream::connect(&path).await.unwrap();
    refused
        .write_all(b"GET /v1/projects HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let answer = timeout(HEALTH_BOUND, read_to_end(&mut refused))
        .await
        .expect("a reserved slot answers at once");
    let refusal_head = String::from_utf8_lossy(&answer).to_ascii_lowercase();
    assert!(answer.starts_with(b"HTTP/1.1 503"));
    assert!(refusal_head.contains("\r\nretry-after: 10\r\n"));
    drop(held);
}

#[tokio::test]
async fn an_idle_keep_alive_connection_is_closed_within_the_bound() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    while !answer.windows(2).any(|window| window == b"\"}") {
        let mut chunk = [0_u8; 512];
        let read = timeout(CLOSE_BOUND, stream.read(&mut chunk))
            .await
            .expect("the health answer arrives")
            .unwrap();
        assert_ne!(read, 0, "the server closed before answering");
        answer.extend_from_slice(&chunk[..read]);
    }
    let rest = timeout(IDLE_BOUND, read_to_end(&mut stream))
        .await
        .expect("the server must close an idle keep-alive connection");
    assert_eq!(rest, Vec::<u8>::new());
}

#[cfg(test)]
fn large_png() -> Vec<u8> {
    png_with_data(LARGE_IMAGE_BYTES)
}

#[cfg(test)]
fn png_with_data(data_bytes: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(png_chunk(*b"IHDR", &[0, 0, 0, 24, 0, 0, 0, 12, 8, 6, 0, 0, 0]));
    bytes.extend(png_chunk(*b"IDAT", &vec![0; data_bytes]));
    bytes.extend(png_chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn png_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[cfg(test)]
fn new_entry() -> NewEntry {
    NewEntry {
        project: "enderbot".parse().unwrap(),
        collection: "pets".parse().unwrap(),
        name: "big.png".parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    }
}

#[tokio::test]
async fn an_upload_that_stops_sending_is_closed_before_the_request_timeout() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(
            b"POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: 100000\r\n\r\n--x\r\n",
        )
        .await
        .unwrap();
    let started = Instant::now();
    timeout(STALL_BOUND, read_to_end(&mut stream))
        .await
        .expect("the server must close an upload that stopped sending");
    assert!(started.elapsed() < STALL_BOUND);
}

#[tokio::test]
async fn image_streams_past_the_cap_answer_busy_while_health_is_served() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    let actor: Actor = "tester".parse().unwrap();
    let added = bank.add(large_png(), &new_entry(), &actor).unwrap();
    let hash = added.image.hash.to_string();
    let (_directory, path) = start_with(directory, bank).await;
    let request = format!("GET /v1/images/{hash} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    let mut held = Vec::with_capacity(IMAGE_STREAM_CAP);
    for _ in 0..IMAGE_STREAM_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut status_line = [0_u8; 12];
        timeout(CLOSE_BOUND, stream.read_exact(&mut status_line))
            .await
            .expect("an image within the cap is answered")
            .unwrap();
        assert_eq!(status_line, *b"HTTP/1.1 200");
        held.push(stream);
    }
    let close_request =
        format!("GET /v1/images/{hash} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    let mut refused = UnixStream::connect(&path).await.unwrap();
    refused.write_all(close_request.as_bytes()).await.unwrap();
    let refusal = timeout(CLOSE_BOUND, read_to_end(&mut refused))
        .await
        .expect("an image past the cap is refused at once");
    assert!(refusal.starts_with(b"HTTP/1.1 503"));
    let mut health = UnixStream::connect(&path).await.unwrap();
    health.write_all(&health_request()).await.unwrap();
    let health_answer = timeout(CLOSE_BOUND, read_to_end(&mut health))
        .await
        .expect("health is served while the image streams hold the cap");
    assert!(health_answer.starts_with(b"HTTP/1.1 200"));
    drop(held);
}

#[tokio::test]
async fn an_upload_that_goes_quiet_mid_part_is_answered_408_within_the_progress_bound() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(
            b"POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: 100000\r\n\r\n--x\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{",
        )
        .await
        .unwrap();
    let answer = timeout(PROGRESS_BOUND, read_to_end(&mut stream))
        .await
        .expect("a quiet upload is answered before the request timeout");
    assert!(answer.starts_with(b"HTTP/1.1 408"));
}

#[cfg(test)]
fn image_upload(declared: usize, sent: usize) -> Vec<u8> {
    let mut upload = format!(
        "POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: {declared}\r\n\r\n--x\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.bin\"\r\n\r\n"
    )
    .into_bytes();
    upload.extend(repeat_n(b'a', sent));
    upload
}

#[tokio::test]
async fn bodies_past_the_in_flight_budget_are_refused_503_with_retry_after() {
    let (_directory, path) = start().await;
    let mut holders = Vec::new();
    for _ in 0..3 {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(HELD_BODY_BYTES + 1024, HELD_BODY_BYTES))
            .await
            .unwrap();
        holders.push(stream);
    }
    let (mut answers, mut sender) = UnixStream::connect(&path).await.unwrap().into_split();
    let overflow = image_upload(OVERFLOW_BODY_BYTES, OVERFLOW_BODY_BYTES);
    tokio::spawn(async move {
        let _ignored_when_refused = sender.write_all(&overflow).await;
    });
    let answer = timeout(TIGHT_ADD_BOUND, async {
        let mut received = Vec::new();
        let _ignored_when_refused = answers.read_to_end(&mut received).await;
        received
    })
    .await
    .expect("a body past the in-flight budget is refused within the tight bound");
    let answer = String::from_utf8_lossy(&answer).to_ascii_lowercase();
    assert!(answer.starts_with("http/1.1 503"), "{answer}");
    assert!(answer.contains("retry-after: 10"), "{answer}");
    drop(holders);
}

#[cfg(test)]
fn normal_add_request() -> Vec<u8> {
    let entry = "{\"project\":\"enderbot\",\"collection\":\"pets\"}";
    let mut body = format!(
        "--x\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{entry}\r\n--x\r\nContent-Disposition: form-data; name=\"image\"; filename=\"tiny.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend(png_with_data(16));
    body.extend_from_slice(b"\r\n--x--\r\n");
    let head = format!(
        "POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = head.into_bytes();
    request.extend(body);
    request
}

#[tokio::test]
async fn four_trickling_uploads_do_not_keep_a_normal_add_out() {
    let (_directory, path) = start().await;
    let mut trickles = Vec::new();
    for _ in 0..WRITE_SLOTS {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(
                b"POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: 100000\r\n\r\n--x\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{",
            )
            .await
            .unwrap();
        trickles.push(tokio::spawn(async move {
            for _ in 0..TRICKLE_STEPS {
                sleep(Duration::from_secs(1)).await;
                if stream.write_all(b" ").await.is_err() {
                    break;
                }
            }
        }));
    }
    sleep(Duration::from_millis(500)).await;
    let mut added = UnixStream::connect(&path).await.unwrap();
    added.write_all(&normal_add_request()).await.unwrap();
    let answer = timeout(TIGHT_ADD_BOUND, read_to_end(&mut added))
        .await
        .expect("a normal add is answered while the trickles hold the slots");
    assert!(
        answer.starts_with(b"HTTP/1.1 201"),
        "a normal add must succeed once the trickles are cut, got {}",
        String::from_utf8_lossy(&answer.iter().take(40).copied().collect::<Vec<u8>>())
    );
    for trickle in trickles {
        trickle.abort();
    }
}

#[tokio::test]
async fn four_slow_uploads_do_not_delay_a_normal_add() {
    let (_directory, path) = start().await;
    let mut trickles = Vec::new();
    for _ in 0..WRITE_SLOTS {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(
                b"POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nx-imagebank-client: test\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: 4194304\r\n\r\n--x\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{",
            )
            .await
            .unwrap();
        trickles.push(tokio::spawn(async move {
            for _ in 0..SLOT_TRICKLE_STEPS {
                sleep(Duration::from_millis(100)).await;
                if stream.write_all(&[b' '; SLOT_TRICKLE_CHUNK]).await.is_err() {
                    break;
                }
            }
        }));
    }
    sleep(Duration::from_millis(500)).await;
    let mut added = UnixStream::connect(&path).await.unwrap();
    added.write_all(&normal_add_request()).await.unwrap();
    let answer = timeout(TIGHT_ADD_BOUND, read_to_end(&mut added))
        .await
        .expect("a normal add is answered within the tight bound while four slow uploads run");
    assert!(answer.starts_with(b"HTTP/1.1 201"));
    for trickle in trickles {
        trickle.abort();
    }
}

#[tokio::test]
async fn a_body_that_stops_sending_releases_its_budget_within_the_stall_bound() {
    let (_directory, path) = start().await;
    let mut holders = Vec::new();
    for _ in 0..3 {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(HELD_BODY_BYTES + 1024, HELD_BODY_BYTES))
            .await
            .unwrap();
        holders.push(stream);
    }
    let stopped = Instant::now();
    for holder in &mut holders {
        let answer = timeout(STALL_CUT_BOUND, read_to_end(holder))
            .await
            .expect("a body that stops sending is cut within the stall bound");
        assert!(
            answer.starts_with(b"HTTP/1.1 408"),
            "a stalled body is answered 408, got {}",
            String::from_utf8_lossy(&answer.iter().take(40).copied().collect::<Vec<u8>>())
        );
    }
    assert!(stopped.elapsed() < PROGRESS_BOUND);
    let mut added = UnixStream::connect(&path).await.unwrap();
    added
        .write_all(&image_upload(OVERFLOW_BODY_BYTES, OVERFLOW_BODY_BYTES))
        .await
        .unwrap();
    let answer = timeout(PROGRESS_BOUND, read_to_end(&mut added))
        .await
        .expect("a following add is answered once the stalled budget is released");
    assert!(
        !answer.starts_with(b"HTTP/1.1 503"),
        "the budget of the stalled bodies must be released before the following add"
    );
}

#[tokio::test]
async fn a_json_body_cut_by_the_floor_answers_408_stalled() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream.write_all(PATCH_START).await.unwrap();
    let answer = timeout(PROGRESS_BOUND, read_to_end(&mut stream))
        .await
        .expect("a JSON body cut by the floor is answered within the progress bound");
    let answer = String::from_utf8_lossy(&answer).to_ascii_lowercase();
    assert!(answer.starts_with("http/1.1 408"), "{answer}");
    assert!(answer.contains("stalled"), "{answer}");
}

const WINDOW_CUT_BOUND: Duration = Duration::from_secs(12);

async fn trickle_until_cut(stream: UnixStream) -> Vec<u8> {
    let (mut reader, mut writer) = stream.into_split();
    let answer = tokio::spawn(async move {
        let mut received = Vec::new();
        reader.read_to_end(&mut received).await.unwrap_or_default();
        received
    });
    while writer.write_all(b"a").await.is_ok() {
        sleep(Duration::from_millis(1900)).await;
    }
    answer.await.unwrap_or_default()
}

#[tokio::test]
async fn a_burst_then_a_trickle_is_cut_within_the_window_and_frees_the_budget() {
    let (_directory, path) = start().await;
    let mut cuts = Vec::new();
    for _ in 0..4 {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(HELD_BODY_BYTES + 1024, HELD_BODY_BYTES))
            .await
            .unwrap();
        cuts.push(tokio::spawn(timeout(WINDOW_CUT_BOUND, trickle_until_cut(stream))));
    }
    for cut in cuts {
        let answer = cut.await.unwrap().expect("cut within the window bound");
        assert!(answer.starts_with(b"HTTP/1.1 408"));
    }
    let mut added = UnixStream::connect(&path).await.unwrap();
    added.write_all(&normal_add_request()).await.unwrap();
    let answer = timeout(TIGHT_ADD_BOUND, read_to_end(&mut added))
        .await
        .expect("admitted once the bursts are cut");
    assert!(answer.starts_with(b"HTTP/1.1 201"));
}
