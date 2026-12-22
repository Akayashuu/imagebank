use super::support::*;

#[cfg(test)]
fn annotate(id: &Value, change: &Value) -> Request<Body> {
    Request::patch(format!("/v1/entries/{id}/annotation"))
        .header("host", HOST)
        .header("content-type", "application/json")
        .header(CLIENT, "test-client")
        .body(Body::from(change.to_string()))
        .unwrap()
}

#[tokio::test]
async fn a_note_if_empty_is_written_once_and_refused_beside_a_note() {
    let (_directory, app) = app();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let (_, added) = json_of(&app, upload(&png(1), "casino_a.png", &entry)).await;
    let id = &added["id"];

    let (_, written) = json_of(&app, annotate(id, &json!({"note_if_empty": "first"}))).await;
    assert_eq!(written["note"], "first");
    let (status, kept) = json_of(&app, annotate(id, &json!({"note_if_empty": "second"}))).await;
    assert_eq!((status, &kept["note"]), (StatusCode::OK, &json!("first")));

    let both = json!({"note": "third", "note_if_empty": "fourth"});
    let refused = error_of(&app, annotate(id, &both)).await;
    assert_eq!(refused, (StatusCode::BAD_REQUEST, "invalid".to_owned()));
    let (_, held) = json_of(&app, get(&format!("/v1/entries/{id}"))).await;
    assert_eq!(held["annotation"]["note"], "first");
}
