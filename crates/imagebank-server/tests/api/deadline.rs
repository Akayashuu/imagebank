use std::io;

use futures_util::future;
use futures_util::stream::{self, StreamExt};
use tokio::time::timeout;

use super::support::*;

#[tokio::test]
async fn a_stalled_upload_is_answered_408_and_stores_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Arc::new(Bank::open(directory.path()).unwrap());
    let app = imagebank_server::router_with_timeout(Arc::clone(&bank), Duration::from_millis(100));
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (parts, _) = upload(&png(9), "stall.png", &entry).into_parts();
    let whole = body::to_bytes(multipart(&png(9), "stall.png", &entry), usize::MAX)
        .await
        .unwrap();
    let head = whole.slice(..whole.len() / 2);
    let stalled =
        Body::from_stream(stream::once(future::ready(Ok::<_, io::Error>(head))).chain(stream::pending()));
    let request = Request::from_parts(parts, stalled);

    let (answered, _) = timeout(Duration::from_secs(5), send(&app, request))
        .await
        .expect("a stalled upload must be answered once its read deadline passes");
    assert_eq!(answered, StatusCode::REQUEST_TIMEOUT);

    let project = Request::post("/v1/projects")
        .header("host", HOST)
        .header("content-type", "application/json")
        .header(CLIENT, "test-client")
        .body(Body::from(json!({"name": "enderbot"}).to_string()))
        .unwrap();
    assert_eq!(json_of(&app, project).await.0, StatusCode::CREATED);
    let (status, page) = json_of(&app, get("/v1/entries?project=enderbot")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["total"], 0, "a 408 upload must store nothing");
}
