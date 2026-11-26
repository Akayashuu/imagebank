use super::*;

const WINDOW_CUT_BOUND: Duration = Duration::from_secs(12);

async fn trickle_until_cut(stream: UnixStream) -> Vec<u8> {
    let (mut reader, mut writer) = stream.into_split();
    let answer = tokio::spawn(async move {
        let mut received = Vec::new();
        reader.read_to_end(&mut received).await.unwrap_or_default();
        received
    });
    while writer.write_all(b"a").await.is_ok() {
        sleep(Duration::from_millis(1900)).await;
    }
    answer.await.unwrap_or_default()
}

#[tokio::test]
async fn a_burst_then_a_trickle_is_cut_within_the_window_and_frees_the_budget() {
    let (_directory, path) = start().await;
    let mut cuts = Vec::new();
    for _ in 0..4 {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(HELD_BODY_BYTES + 1024, HELD_BODY_BYTES))
            .await
            .unwrap();
        cuts.push(tokio::spawn(timeout(WINDOW_CUT_BOUND, trickle_until_cut(stream))));
    }
    for cut in cuts {
        let answer = cut.await.unwrap().expect("cut within the window bound");
        assert!(answer.starts_with(b"HTTP/1.1 408"));
    }
    let mut added = UnixStream::connect(&path).await.unwrap();
    added.write_all(&normal_add_request()).await.unwrap();
    let answer = timeout(TIGHT_ADD_BOUND, read_to_end(&mut added))
        .await
        .expect("admitted once the bursts are cut");
    assert!(answer.starts_with(b"HTTP/1.1 201"));
}

#[tokio::test]
async fn a_client_sending_past_the_budget_reads_busy_and_is_not_reset() {
    let (_directory, path) = start().await;
    let mut holders = Vec::new();
    for _ in 0..4 {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(HELD_BODY_BYTES + 1024, HELD_BODY_BYTES))
            .await
            .unwrap();
        holders.push(stream);
    }
    let mut refused = UnixStream::connect(&path).await.unwrap();
    let sent = refused
        .write_all(&image_upload(OVERFLOW_BODY_BYTES, OVERFLOW_BODY_BYTES))
        .await;
    let mut answer = Vec::new();
    let read = timeout(PROGRESS_BOUND, refused.read_to_end(&mut answer)).await;
    assert!(sent.is_ok(), "the refused body is read to its end, got {sent:?}");
    assert!(
        matches!(read, Ok(Ok(_))),
        "the 503 arrives without a reset, got {read:?}"
    );
    assert!(
        answer.starts_with(b"HTTP/1.1 503"),
        "a refused body is answered 503"
    );
    assert!(
        String::from_utf8_lossy(&answer)
            .to_ascii_lowercase()
            .contains("connection: close"),
        "the 503 closes the connection"
    );
    drop(holders);
}
