pub(crate) use std::sync::Arc;
pub(crate) use std::time::Duration;

pub(crate) use axum::Router;
pub(crate) use axum::body::{self, Body};
pub(crate) use axum::http::{Method, Request, StatusCode};
pub(crate) use imagebank_core::Bank;
pub(crate) use imagebank_server::MAX_BODY_BYTES;
pub(crate) use serde_json::{Value, json};
pub(crate) use tempfile::TempDir;
pub(crate) use tokio::task::JoinSet;
pub(crate) use tower::ServiceExt;

pub(crate) const BOUNDARY: &str = "imagebank-test-boundary";
pub(crate) const HOST: &str = "localhost";
pub(crate) const CLIENT: &str = "x-imagebank-client";

#[cfg(test)]
pub(crate) fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 24, 0, 0, 0, 12, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IDAT", &[1]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
pub(crate) fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&kind, data).to_be_bytes());
    bytes
}

#[cfg(test)]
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

#[cfg(test)]
pub(crate) fn app() -> (TempDir, Router) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    (directory, imagebank_server::router(Arc::new(bank)))
}

#[cfg(test)]
pub(crate) fn multipart(image: &[u8], file_name: &str, entry: &Value) -> Body {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"entry\"\r\n\r\n{entry}\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{file_name}\"\r\n\
         Content-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(image);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    Body::from(body)
}

#[cfg(test)]
pub(crate) async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, bytes.to_vec())
}

#[cfg(test)]
pub(crate) async fn error_of(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let (status, body) = json_of(app, request).await;
    (
        status,
        body["error"]["code"].as_str().unwrap_or_default().to_owned(),
    )
}

#[cfg(test)]
pub(crate) async fn json_of(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let (status, bytes) = send(app, request).await;
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[cfg(test)]
pub(crate) fn get(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header("host", HOST)
        .body(Body::empty())
        .unwrap()
}

#[cfg(test)]
pub(crate) fn upload(image: &[u8], file_name: &str, entry: &Value) -> Request<Body> {
    Request::post("/v1/entries")
        .header("host", HOST)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("x-imagebank-actor", "agent:test")
        .header(CLIENT, "test-client")
        .body(multipart(image, file_name, entry))
        .unwrap()
}
