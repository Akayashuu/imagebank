use super::support::*;

fn search_with_tags(count: usize) -> Request<Body> {
    let tags: String = (0..count).fold(String::new(), |query, index| format!("{query}&tag=tag-{index}"));
    get(&format!("/v1/entries?limit=1{tags}"))
}

#[tokio::test]
async fn a_search_with_tags_at_the_cap_is_answered() {
    let (_directory, app) = app();
    let (status, page) = json_of(&app, search_with_tags(64)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["total"], 0);
}

#[tokio::test]
async fn a_search_with_one_tag_over_the_cap_is_a_bad_request() {
    let (_directory, app) = app();
    let (status, body) = json_of(&app, search_with_tags(65)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("at most 64 tags"), "{message}");
}
