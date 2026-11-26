//! The served binary stops on SIGTERM while an upload waits behind a collection.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXIT_BOUND: Duration = Duration::from_secs(40);
const READY_WAIT: Duration = Duration::from_secs(10);

fn wait_until_listening(socket: &Path) {
    let started = Instant::now();
    while UnixStream::connect(socket).is_err() {
        assert!(started.elapsed() < READY_WAIT, "the server never listened");
        thread::sleep(Duration::from_millis(50));
    }
}

fn upload_request() -> Vec<u8> {
    let boundary = "shutdown-boundary";
    let entry = r#"{"project":"enderbot","collection":"pets"}"#;
    let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
    image.extend_from_slice(&[0, 0, 0, 13]);
    image.extend_from_slice(b"IHDR");
    image.extend_from_slice(&[0, 0, 0, 8, 0, 0, 0, 8, 8, 6, 0, 0, 0]);
    image.extend_from_slice(&crc32(b"IHDR", &[0, 0, 0, 8, 0, 0, 0, 8, 8, 6, 0, 0, 0]).to_be_bytes());
    image.extend_from_slice(&[0, 0, 0, 1]);
    image.extend_from_slice(b"IDAT");
    image.extend_from_slice(&[1]);
    image.extend_from_slice(&crc32(b"IDAT", &[1]).to_be_bytes());
    image.extend_from_slice(&[0, 0, 0, 0]);
    image.extend_from_slice(b"IEND");
    image.extend_from_slice(&crc32(b"IEND", &[]).to_be_bytes());
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{entry}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"stop.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&image);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let head = format!(
        "POST /v1/entries HTTP/1.1\r\nHost: localhost\r\nX-Imagebank-Client: test\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = head.into_bytes();
    request.extend_from_slice(&body);
    request
}

fn wait_for_exit(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() > EXIT_BOUND {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn sigterm_stops_the_server_while_an_upload_waits_behind_a_collection() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("bank");
    imagebank_core::Bank::open(&data).unwrap();
    let collection_lock = File::options().write(true).open(data.join("gc.lock")).unwrap();
    collection_lock.lock().unwrap();

    let socket: PathBuf = data.join("imagebank.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(&data)
        .arg("serve")
        .arg("--socket")
        .arg(&socket)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until_listening(&socket);

    let mut client = UnixStream::connect(&socket).unwrap();
    client.write_all(&upload_request()).unwrap();
    thread::sleep(Duration::from_millis(300));

    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let status = wait_for_exit(&mut child).unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap();
    drop(collection_lock);

    assert!(
        status.is_some(),
        "the server did not exit within {EXIT_BOUND:?} of SIGTERM"
    );
    assert!(answer.starts_with("HTTP/1.1 503"), "unexpected answer: {answer}");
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
