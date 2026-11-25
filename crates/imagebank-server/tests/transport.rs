//! The connection layer: a stalled header is closed, and connections are capped.

use std::future::pending;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use imagebank_core::Bank;
use imagebank_server::serve;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const CONNECTION_CAP: usize = 256;
const CLOSE_BOUND: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_secs(1);

#[cfg(test)]
async fn start() -> (TempDir, SocketAddr) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, bank, pending()));
    (directory, address)
}

#[cfg(test)]
fn health_request(address: SocketAddr) -> Vec<u8> {
    format!("GET /v1/health HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n").into_bytes()
}

#[cfg(test)]
async fn read_to_end(stream: &mut TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    stream.read_to_end(&mut received).await.unwrap();
    received
}

#[tokio::test]
async fn a_stalled_header_is_closed_within_the_bound() {
    let (_directory, address) = start().await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(format!("GET /v1/health HTTP/1.1\r\nHost: {address}\r\nX-A:").as_bytes())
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
    let (_directory, address) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut waiting = TcpStream::connect(address).await.unwrap();
    waiting.write_all(&health_request(address)).await.unwrap();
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
