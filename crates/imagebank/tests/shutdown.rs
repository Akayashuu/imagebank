//! The served binary stops on SIGTERM while an upload waits behind a collection.

use std::fs::File;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXIT_BOUND: Duration = Duration::from_secs(40);
const READY_WAIT: Duration = Duration::from_secs(10);

#[cfg(test)]
fn free_address() -> SocketAddr {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    listener.local_addr().unwrap()
}

#[cfg(test)]
fn wait_until_listening(address: SocketAddr) {
    let started = Instant::now();
    while TcpStream::connect(address).is_err() {
        assert!(started.elapsed() < READY_WAIT, "the server never listened");
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
fn upload_request(address: SocketAddr) -> Vec<u8> {
    let boundary = "shutdown-boundary";
    let entry = r#"{"project":"enderbot","collection":"pets"}"#;
    let mut image = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    image.extend_from_slice(&[0, 0, 0, 8, 0, 0, 0, 8, 8, 6, 0, 0, 0, 0, 0, 0, 0, 1]);
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{entry}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"stop.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&image);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let head = format!(
        "POST /v1/entries HTTP/1.1\r\nHost: {address}\r\nX-Imagebank-Client: test\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = head.into_bytes();
    request.extend_from_slice(&body);
    request
}

#[cfg(test)]
fn wait_for_exit(child: &mut Child) -> Option<ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if started.elapsed() > EXIT_BOUND {
            return None;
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

    let address = free_address();
    let mut child = Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(&data)
        .args(["serve", "--listen", &address.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until_listening(address);

    let mut client = TcpStream::connect(address).unwrap();
    client.write_all(&upload_request(address)).unwrap();
    thread::sleep(Duration::from_millis(300));

    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let status = wait_for_exit(&mut child);
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap_or_default();
    drop(collection_lock);

    assert!(
        status.is_some(),
        "the server did not exit within {EXIT_BOUND:?} of SIGTERM"
    );
    assert!(
        answer.contains("503") || answer.is_empty(),
        "unexpected answer: {answer}"
    );
}
