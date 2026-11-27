use std::fs::File;

use imagebank_server::router_with_timeout;
use tokio::time::{sleep, timeout};

use super::support::*;

#[tokio::test]
async fn an_add_outlasting_the_budget_answers_its_own_outcome_never_408() {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path()).unwrap();
    let app = router_with_timeout(Arc::new(bank), Duration::from_millis(500));
    let gate = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(directory.path().join("gc.lock"))
        .unwrap();
    gate.lock().unwrap();
    let entry = json!({"project": "enderbot", "collection": "pets"});
    let slow_add = tokio::spawn({
        let app = app.clone();
        async move { send(&app, upload(&png(41), "slow.png", &entry)).await }
    });
    sleep(Duration::from_millis(1500)).await;
    drop(gate);

    let (status, bytes) = timeout(Duration::from_secs(20), slow_add)
        .await
        .expect("the add is answered once its write finishes")
        .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&bytes));
    let added: Value = serde_json::from_slice(&bytes).unwrap();
    let (_, page) = json_of(&app, get("/v1/entries?project=enderbot")).await;
    assert_eq!(page["total"], 1);
    assert_eq!(added["name"], "slow");
}
