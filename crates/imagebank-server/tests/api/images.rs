use std::fs;
use std::path::{Path, PathBuf};

use super::support::*;

#[tokio::test]
async fn an_image_streams_with_its_hash_as_etag_and_answers_304() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (_, added) = json_of(&app, upload(&png(7), "stream.png", &entry)).await;
    let hash = added["image"]["hash"].as_str().unwrap().to_owned();
    let uri = format!("/v1/images/{hash}");

    let response = app.clone().oneshot(get(&uri)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/png");
    assert_eq!(response.headers()["etag"], format!("\"{hash}\"").as_str());
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        response.headers()["content-length"],
        png(7).len().to_string().as_str()
    );
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let bytes = body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(bytes.as_ref(), png(7).as_slice());

    let etag = format!("\"{hash}\"");
    let revalidate = Request::get(&uri)
        .header("host", HOST)
        .header("if-none-match", etag.as_str())
        .body(Body::empty())
        .unwrap();
    let (status, body) = send(&app, revalidate).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(body, Vec::<u8>::new());

    let stale = Request::get(&uri)
        .header("host", HOST)
        .header("if-none-match", "\"not-this-one\"")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, stale).await.0, StatusCode::OK);
}

#[cfg(test)]
fn stored_blob(blobs: &Path, hash: &str) -> PathBuf {
    fs::read_dir(blobs)
        .unwrap()
        .flat_map(|shard| fs::read_dir(shard.unwrap().path()).unwrap())
        .map(|file| file.unwrap().path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(hash))
        })
        .unwrap()
}

#[tokio::test]
async fn a_stream_past_the_limit_is_refused_before_the_blob_is_hashed() {
    let (directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (_, added) = json_of(&app, upload(&png(8), "held.png", &entry)).await;
    let hash = added["image"]["hash"].as_str().unwrap().to_owned();
    let uri = format!("/v1/images/{hash}");
    let mut held = Vec::new();
    for _ in 0..128 {
        let response = app.clone().oneshot(get(&uri)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        held.push(response);
    }
    fs::write(stored_blob(&directory.path().join("blobs"), &hash), png(13)).unwrap();
    let refused = app.clone().oneshot(get(&uri)).await.unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    held.clear();
    let tampered = app.clone().oneshot(get(&uri)).await.unwrap();
    assert_eq!(tampered.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn writes_wait_for_a_slot_and_answer_busy_when_the_bank_stays_held() {
    use std::fs::File;
    use std::time::Instant;

    let (directory, app) = app();
    let gate = File::open(directory.path()).unwrap();
    gate.lock().unwrap();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let started = Instant::now();
    let mut uploads = JoinSet::new();
    for salt in 0..12 {
        let app = app.clone();
        let entry = entry.clone();
        uploads.spawn(async move {
            let (status, body) = error_of(&app, upload(&png(salt), "held.png", &entry)).await;
            (status, body, Instant::now())
        });
    }
    let mut answered = 0;
    while let Some(outcome) = uploads.join_next().await {
        let (status, code, finished) = outcome.unwrap();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(code, "busy");
        assert!(finished.duration_since(started) < Duration::from_secs(30));
        answered += 1;
    }
    assert_eq!(answered, 12);
    drop(gate);
}

#[tokio::test]
async fn a_range_answers_the_bytes_asked_for_and_nothing_else() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (_, added) = json_of(&app, upload(&png(9), "range.png", &entry)).await;
    let hash = added["image"]["hash"].as_str().unwrap().to_owned();
    let uri = format!("/v1/images/{hash}");
    let whole = png(9);
    let length = whole.len();

    let ranged = |range: &str| {
        Request::get(&uri)
            .header("host", HOST)
            .header("range", range)
            .body(Body::empty())
            .unwrap()
    };

    let response = app.clone().oneshot(ranged("bytes=2-5")).await.unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers()["content-range"],
        format!("bytes 2-5/{length}").as_str()
    );
    assert_eq!(response.headers()["content-length"], "4");
    assert_eq!(response.headers()["accept-ranges"], "bytes");
    let ranged_bytes = body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(ranged_bytes.as_ref(), &whole[2..=5]);

    let tail = app.clone().oneshot(ranged("bytes=-3")).await.unwrap();
    assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
    let tail_bytes = body::to_bytes(tail.into_body(), usize::MAX).await.unwrap();
    assert_eq!(tail_bytes.as_ref(), &whole[length - 3..]);

    let open = app.clone().oneshot(ranged("bytes=10-")).await.unwrap();
    assert_eq!(open.status(), StatusCode::PARTIAL_CONTENT);
    let open_bytes = body::to_bytes(open.into_body(), usize::MAX).await.unwrap();
    assert_eq!(open_bytes.as_ref(), &whole[10..]);

    let past_end = app
        .clone()
        .oneshot(ranged(&format!("bytes=5-{}", length + 100)))
        .await
        .unwrap();
    assert_eq!(past_end.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        past_end.headers()["content-range"],
        format!("bytes 5-{}/{length}", length - 1).as_str()
    );

    let unsatisfiable = app
        .clone()
        .oneshot(ranged(&format!("bytes={length}-")))
        .await
        .unwrap();
    assert_eq!(unsatisfiable.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        unsatisfiable.headers()["content-range"],
        format!("bytes */{length}").as_str()
    );

    let several = app.clone().oneshot(ranged("bytes=0-1,4-5")).await.unwrap();
    assert_eq!(several.status(), StatusCode::OK);
    let several_bytes = body::to_bytes(several.into_body(), usize::MAX).await.unwrap();
    assert_eq!(several_bytes.as_ref(), whole.as_slice());
}

#[tokio::test]
async fn an_upload_confusable_with_a_stored_name_answers_conflict() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    json_of(&app, upload(&png(9), "cop.png", &entry)).await;
    assert_eq!(
        error_of(&app, upload(&png(10), "сор.png", &entry)).await,
        (StatusCode::CONFLICT, "conflict".to_owned())
    );
}

#[tokio::test]
async fn an_io_failure_in_the_bank_answers_without_a_path() {
    let (directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (_, added) = json_of(&app, upload(&png(11), "gone.png", &entry)).await;
    let hash = added["image"]["hash"].as_str().unwrap().to_owned();
    fs::remove_dir_all(directory.path().join("blobs")).unwrap();
    let (status, body) = json_of(&app, get(&format!("/v1/images/{hash}"))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!body.to_string().contains(&*directory.path().to_string_lossy()));
}

#[tokio::test]
async fn an_upload_names_its_source_by_file_name_not_by_an_absolute_path() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets", "source_path": "/srv/private/photo.png"});
    let (_, body) = json_of(&app, upload(&png(12), "photo.png", &entry)).await;
    assert!(!body.to_string().contains("/srv/private"));
    assert!(body.to_string().contains("\"photo.png\""));
}

#[tokio::test]
async fn an_upload_with_a_parent_step_in_its_source_is_stored_as_its_file_name() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets", "source_path": "../../x/photo.png"});
    let (_, body) = json_of(&app, upload(&png(12), "photo.png", &entry)).await;
    assert!(!body.to_string().contains("../"));
    assert!(body.to_string().contains("\"photo.png\""));
}

#[tokio::test]
async fn an_upload_keeps_no_generation_secret_and_says_what_it_dropped() {
    let (_directory, app) = app();
    let entry = json!({
        "project": "enderbot", "collection": "pets",
        "generation": {"generator": "pixellab", "options": {
            "api_key": "sk-LEAKKEY123456789", "steps": 20, "style": "sk-LEAKTOKEN123456789"
        }}
    });
    let (status, added) = json_of(&app, upload(&png(9), "secret.png", &entry)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(added["redaction"]["dropped"], 1);
    assert_eq!(added["redaction"]["redacted"], 1);
    let id = added["id"].as_i64().unwrap();
    let (_, stored) = send(&app, get(&format!("/v1/entries/{id}"))).await;
    let stored = String::from_utf8(stored).unwrap();
    assert!(!stored.contains("LEAK"), "{stored}");
    assert!(!stored.contains("api_key"), "{stored}");
}
