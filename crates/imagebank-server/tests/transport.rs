//! The connection layer: a stalled header is closed, and connections are capped.

use std::future::pending;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use imagebank_core::Bank;
use imagebank_server::{bind, make_private, serve};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

const CONNECTION_CAP: usize = 256;
const CLOSE_BOUND: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_secs(1);
const IDLE_BOUND: Duration = Duration::from_secs(15);

#[cfg(test)]
async fn start() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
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
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut waiting = UnixStream::connect(&path).await.unwrap();
    waiting.write_all(&health_request()).await.unwrap();
    let mut first = [0_u8; 1];
    assert!(
        timeout(PROBE_WAIT, waiting.read(&mut first)).await.is_err(),
        "a connection past the cap must not be served while the others hold the slots"
    );
    drop(held);
    let answer = timeout(CLOSE_BOUND, read_to_end(&mut waiting))
        .await
        .expect("the waiting connection is served once slots free up");
    assert!(answer.starts_with(b"HTTP/1.1 200"));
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
