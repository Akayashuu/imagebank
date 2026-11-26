//! The API through its router, request by request.

use std::sync::Arc;

use axum::Router;
use axum::body::{self, Body};
use axum::http::{Method, Request, StatusCode};
use imagebank_core::Bank;
use imagebank_server::MAX_BODY_BYTES;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const BOUNDARY: &str = "imagebank-test-boundary";
const HOST: &str = "localhost";
const CLIENT: &str = "x-imagebank-client";

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 24, 0, 0, 0, 12, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[cfg(test)]
fn app() -> (TempDir, Router) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    (directory, imagebank_server::router(Arc::new(bank)))
}

#[cfg(test)]
fn multipart(image: &[u8], file_name: &str, entry: &Value) -> Body {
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
async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, bytes.to_vec())
}

#[cfg(test)]
async fn error_of(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let (status, body) = json_of(app, request).await;
    (
        status,
        body["error"]["code"].as_str().unwrap_or_default().to_owned(),
    )
}

#[cfg(test)]
async fn json_of(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let (status, bytes) = send(app, request).await;
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[cfg(test)]
fn get(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header("host", HOST)
        .body(Body::empty())
        .unwrap()
}

#[cfg(test)]
fn upload(image: &[u8], file_name: &str, entry: &Value) -> Request<Body> {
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

#[tokio::test]
async fn health_answers_ok() {
    let (_directory, app) = app();
    let (status, body) = json_of(&app, get("/v1/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn an_upload_is_found_served_annotated_and_journaled() {
    let (_directory, app) = app();
    let entry = json!({
        "project": "enderbot",
        "collection": "pets",
        "generation": {"generator": "pixellab", "prompt": "purple dice", "seed": 11},
        "annotation": {"tags_add": ["casino"]}
    });
    let (added_status, added) = json_of(&app, upload(&png(1), "casino_a.png", &entry)).await;
    assert_eq!(added_status, StatusCode::CREATED);
    assert_eq!(added["name"], "casino_a");
    let id = added["id"].as_i64().unwrap();
    let hash = added["image"]["hash"].as_str().unwrap();

    let (served_status, bytes) = send(&app, get(&format!("/v1/images/{hash}"))).await;
    assert_eq!(served_status, StatusCode::OK);
    assert_eq!(bytes, png(1));

    let (_, page) = json_of(&app, get("/v1/entries?tag=casino&text=DICE&project=enderbot")).await;
    assert_eq!(page["total"], 1);

    let change = Request::builder()
        .method(Method::PATCH)
        .uri(format!("/v1/entries/{id}/annotation"))
        .header("host", HOST)
        .header("content-type", "application/json")
        .header(CLIENT, "test-client")
        .body(Body::from(json!({"status": "keep", "rating": 5}).to_string()))
        .unwrap();
    let (annotated_status, annotation) = json_of(&app, change).await;
    assert_eq!(annotated_status, StatusCode::OK);
    assert_eq!(annotation["status"], "keep");

    let (_, history) = json_of(&app, get(&format!("/v1/entries/{id}/history"))).await;
    let actors: Vec<&str> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["actor"].as_str().unwrap())
        .collect();
    assert_eq!(actors, ["agent:test", "agent:test", "api", "api"]);
}

#[tokio::test]
async fn a_body_over_the_limit_is_refused_as_too_large() {
    let (_directory, app) = app();
    let mut payload =
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"padding\"\r\n\r\n").into_bytes();
    payload.resize(payload.len() + MAX_BODY_BYTES, b'x');
    payload.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::post("/v1/entries")
        .header("host", HOST)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("x-imagebank-actor", "agent:test")
        .header(CLIENT, "test-client")
        .body(Body::from(payload))
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::PAYLOAD_TOO_LARGE, "too_large".to_owned())
    );
}

#[tokio::test]
async fn errors_carry_their_code() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    assert_eq!(
        error_of(&app, upload(b"not an image", "x.png", &entry)).await,
        (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_image".to_owned())
    );
    let mut trailing = png(5);
    trailing.push(0);
    assert_eq!(
        error_of(&app, upload(&trailing, "trailing.png", &entry)).await,
        (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_image".to_owned())
    );
    json_of(&app, upload(&png(2), "a.png", &entry)).await;
    assert_eq!(
        error_of(&app, upload(&png(3), "a.png", &entry)).await,
        (StatusCode::CONFLICT, "conflict".to_owned())
    );
    assert_eq!(
        error_of(&app, get("/v1/entries/99")).await,
        (StatusCode::NOT_FOUND, "not_found".to_owned())
    );
    assert_eq!(
        error_of(&app, get("/v1/entries?colour=red")).await,
        (StatusCode::BAD_REQUEST, "invalid".to_owned())
    );
    assert_eq!(
        error_of(&app, get("/v1/entries?collection=pets")).await,
        (StatusCode::BAD_REQUEST, "invalid".to_owned())
    );
}

#[tokio::test]
async fn creating_a_project_twice_answers_created_then_ok() {
    let (_directory, app) = app();
    let create = || {
        Request::post("/v1/projects")
            .header("host", HOST)
            .header("content-type", "application/json")
            .header(CLIENT, "test-client")
            .body(Body::from(json!({"name": "shangdi"}).to_string()))
            .unwrap()
    };
    assert_eq!(json_of(&app, create()).await.0, StatusCode::CREATED);
    assert_eq!(json_of(&app, create()).await.0, StatusCode::OK);
    let (_, collections) = json_of(&app, get("/v1/projects/shangdi/collections")).await;
    assert_eq!(collections, json!([]));
}

#[tokio::test]
async fn a_request_from_another_site_is_refused_and_same_origin_is_served() {
    let (_directory, app) = app();
    for site in ["cross-site", "same-site"] {
        let request = Request::get("/v1/projects")
            .header("host", HOST)
            .header("sec-fetch-site", site)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            error_of(&app, request).await,
            (StatusCode::FORBIDDEN, "cross_site".to_owned())
        );
    }
    for site in ["same-origin", "none"] {
        let request = Request::get("/v1/projects")
            .header("host", HOST)
            .header("sec-fetch-site", site)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, request).await.0, StatusCode::OK);
    }
}

#[tokio::test]
async fn a_tcp_address_is_no_longer_a_host_of_this_server() {
    let (_directory, app) = app();
    let request = Request::get("/v1/projects")
        .header("host", "127.0.0.1:7420")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::MISDIRECTED_REQUEST, "misdirected".to_owned())
    );
}

#[tokio::test]
async fn a_foreign_host_is_misdirected_and_reads_nothing() {
    let (_directory, app) = app();
    let request = Request::get("/v1/projects")
        .header("host", "evil.example:7420")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::MISDIRECTED_REQUEST, "misdirected".to_owned())
    );
}

#[tokio::test]
async fn a_foreign_origin_cannot_write() {
    let (_directory, app) = app();
    let request = Request::post("/v1/projects")
        .header("host", HOST)
        .header("origin", "http://evil.example")
        .header("content-type", "application/json")
        .header(CLIENT, "herrscher")
        .body(Body::from(json!({"name": "shangdi"}).to_string()))
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::FORBIDDEN, "forbidden_origin".to_owned())
    );
    let (_, projects) = json_of(&app, get("/v1/projects")).await;
    assert_eq!(projects, json!([]));
}

#[tokio::test]
async fn a_write_without_the_client_header_is_refused_and_stores_nothing() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let request = Request::post("/v1/projects")
        .header("host", HOST)
        .header("content-type", "application/json")
        .body(Body::from(json!({"name": "shangdi"}).to_string()))
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::FORBIDDEN, "client_header_required".to_owned())
    );
    let (_, projects) = json_of(&app, get("/v1/projects")).await;
    assert_eq!(projects, json!([]));
    let image = Request::post("/v1/entries")
        .header("host", HOST)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(multipart(&png(4), "b.png", &entry))
        .unwrap();
    assert_eq!(
        error_of(&app, image).await,
        (StatusCode::FORBIDDEN, "client_header_required".to_owned())
    );
}

#[tokio::test]
async fn a_loopback_origin_naming_its_client_may_write() {
    let (_directory, app) = app();
    let request = Request::post("/v1/projects")
        .header("host", "localhost")
        .header("origin", "http://localhost")
        .header("content-type", "application/json")
        .header(CLIENT, "herrscher")
        .body(Body::from(json!({"name": "shangdi"}).to_string()))
        .unwrap();
    assert_eq!(json_of(&app, request).await.0, StatusCode::CREATED);
}

#[tokio::test]
async fn a_request_with_two_host_headers_is_invalid() {
    let (_directory, app) = app();
    let request = Request::get("/v1/projects")
        .header("host", HOST)
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::BAD_REQUEST, "invalid".to_owned())
    );
}

#[tokio::test]
async fn an_absolute_uri_naming_a_foreign_authority_is_misdirected() {
    let (_directory, app) = app();
    let request = Request::get("http://evil.example:7420/v1/projects")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        error_of(&app, request).await,
        (StatusCode::MISDIRECTED_REQUEST, "misdirected".to_owned())
    );
}

#[tokio::test]
async fn an_absolute_uri_naming_a_loopback_authority_is_served() {
    let (_directory, app) = app();
    let request = Request::get("http://localhost/v1/health")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    assert_eq!(json_of(&app, request).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_rating_filter_that_is_not_a_number_is_invalid_and_named() {
    let (_directory, app) = app();
    let (status, body) = json_of(&app, get("/v1/entries?min_rating=five")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    assert!(body["error"]["message"].as_str().unwrap().contains("`five`"));
}
