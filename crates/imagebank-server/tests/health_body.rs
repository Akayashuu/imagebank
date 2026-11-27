//! A body sent to the health socket is refused before the server reads it.

use std::fs::read_to_string;
use std::future::pending;
use std::time::Duration;

use imagebank_core::Bank;
use imagebank_server::{bind, bind_health, health_path, make_private, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

const BODY_BYTES: usize = 16 * 1024 * 1024;
const READ_BOUND: u64 = 4 * 1024;
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

#[cfg(test)]
fn bytes_read_by_this_process() -> u64 {
    read_to_string("/proc/self/io")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn a_body_on_the_health_socket_is_refused_400_after_at_most_a_few_kib_are_read() {
    let directory = tempfile::tempdir().unwrap();
    make_private(directory.path()).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let main = directory.path().join("imagebank.sock");
    let listener = bind(&main).await.unwrap();
    let health = bind_health(&health_path(&main)).await.unwrap();
    tokio::spawn(serve(listener, health, bank, pending()));

    let stream = UnixStream::connect(health_path(&main)).await.unwrap();
    let head =
        format!("POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nContent-Length: {BODY_BYTES}\r\n\r\n");
    let before = bytes_read_by_this_process();
    let (mut reader, mut writer) = stream.into_split();
    writer.write_all(head.as_bytes()).await.unwrap();
    let body = vec![b'a'; BODY_BYTES];
    let writing = tokio::spawn(async move {
        let _written = writer.write_all(&body).await;
    });
    let mut answer = Vec::new();
    let _outcome = timeout(ANSWER_WITHIN, reader.read_to_end(&mut answer))
        .await
        .unwrap();
    let read_by_server = bytes_read_by_this_process() - before;
    writing.abort();

    let text = String::from_utf8_lossy(&answer).to_ascii_lowercase();
    assert!(text.starts_with("http/1.1 400"), "answer was {text:?}");
    assert!(text.contains("connection: close"), "answer was {text:?}");
    assert!(
        read_by_server <= READ_BOUND + u64::try_from(head.len()).unwrap(),
        "this process read {read_by_server} bytes around the refused request"
    );
}
