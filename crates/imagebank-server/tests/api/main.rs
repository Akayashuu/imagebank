//! The API through its router, request by request.

mod annotation;
mod echo;
mod images;
mod search_limits;
mod support;
mod text_limits;

use support::*;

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
    for row in history.as_array().unwrap() {
        assert_eq!(row["via"], "http");
    }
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
    assert_eq!(
        body["error"]["message"],
        "`min_rating`: a rating is a whole number from 0 to 5"
    );
}

#[tokio::test]
async fn every_response_says_no_sniffing_and_same_origin() {
    let (_directory, app) = app();
    let response = app.clone().oneshot(get("/v1/health")).await.unwrap();
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["cross-origin-resource-policy"], "same-origin");
    let missing = app.clone().oneshot(get("/v1/nothing-here")).await.unwrap();
    assert_eq!(missing.headers()["x-content-type-options"], "nosniff");
    assert_eq!(missing.headers()["cross-origin-resource-policy"], "same-origin");
}

#[tokio::test]
async fn a_page_holds_one_to_the_maximum_entries_over_http() {
    let (_directory, app) = app();
    let (largest, _) = json_of(&app, get("/v1/entries?limit=500")).await;
    assert_eq!(largest, StatusCode::OK);
    let (over, _) = json_of(&app, get("/v1/entries?limit=501")).await;
    assert_eq!(over, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_search_pages_on_its_cursor_and_refuses_a_malformed_one() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    json_of(&app, upload(&png(1), "one.png", &entry)).await;
    json_of(&app, upload(&png(2), "two.png", &entry)).await;
    let (first_status, first) = json_of(&app, get("/v1/entries?limit=1")).await;
    assert_eq!(first_status, StatusCode::OK);
    let next = first["next"].as_str().unwrap().to_owned();
    let (second_status, second) = json_of(&app, get(&format!("/v1/entries?limit=1&after={next}"))).await;
    assert_eq!(second_status, StatusCode::OK);
    assert_ne!(first["entries"][0]["id"], second["entries"][0]["id"]);
    for malformed in [
        "nonsense",
        "1700000000000",
        "99999999999999999999.1",
        "1700000000000.0",
    ] {
        let (refused, _) = error_of(&app, get(&format!("/v1/entries?after={malformed}"))).await;
        assert_eq!(refused, StatusCode::BAD_REQUEST, "{malformed}");
    }
    let (forged_status, _) = json_of(&app, get("/v1/entries?after=1.1")).await;
    assert_eq!(forged_status, StatusCode::OK);
}
