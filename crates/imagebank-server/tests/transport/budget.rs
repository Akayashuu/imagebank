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

const PINNED_CONNECTIONS: usize = 4;
const PINNED_BODY_BYTES: usize = 32 * 1024 * 1024 - 4 * 1024;
const PINNED_TRICKLE: Duration = Duration::from_millis(500);
const REFUSAL_BURST: usize = 300;
const REFUSED_CHUNK_BYTES: usize = 64 * 1024;
const REFUSAL_PROBE: Duration = Duration::from_secs(1);
const OPEN_PROBE: Duration = Duration::from_millis(300);

async fn reads_more_bytes(stream: &mut UnixStream) -> bool {
    let first = stream.write_all(b"a").await.is_ok();
    sleep(OPEN_PROBE).await;
    first && stream.write_all(b"a").await.is_ok()
}

#[tokio::test]
async fn refusals_and_their_drains_stay_within_the_connection_cap() {
    let (_directory, path) = start().await;
    let mut pinned = Vec::new();
    for _ in 0..PINNED_CONNECTIONS {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(PINNED_BODY_BYTES + 1024, PINNED_BODY_BYTES))
            .await
            .unwrap();
        pinned.push(tokio::spawn(async move {
            loop {
                sleep(PINNED_TRICKLE).await;
                if stream.write_all(b"a").await.is_err() {
                    break;
                }
            }
        }));
    }
    let mut probes = Vec::with_capacity(REFUSAL_BURST);
    for _ in 0..REFUSAL_BURST {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream
            .write_all(&image_upload(OVERFLOW_BODY_BYTES, REFUSED_CHUNK_BYTES))
            .await
            .unwrap();
        probes.push(tokio::spawn(async move {
            let mut status = [0_u8; 12];
            let answered = matches!(
                timeout(REFUSAL_PROBE, stream.read_exact(&mut status)).await,
                Ok(Ok(_))
            );
            let still_open = answered && reads_more_bytes(&mut stream).await;
            (still_open, stream)
        }));
    }
    let mut kept_open = Vec::with_capacity(REFUSAL_BURST);
    let mut open = 0_usize;
    for probe in probes {
        let (still_open, stream) = probe.await.unwrap();
        if still_open {
            open += 1;
        }
        kept_open.push(stream);
    }
    for holder in pinned {
        holder.abort();
    }
    let slots = CONNECTION_CAP + RESERVED_CONNECTIONS;
    assert!(
        open + PINNED_CONNECTIONS <= slots,
        "{open} refused and {PINNED_CONNECTIONS} pinned connections stayed open at once, the {slots} slots are the cap"
    );
}

const SILENT_BEFORE_WRITING: Duration = Duration::from_millis(2500);
const LATE_CHUNKS: usize = 20;
const LATE_CHUNK_PAUSE: Duration = Duration::from_millis(100);

#[tokio::test]
async fn a_client_still_writing_after_a_stall_cut_reads_408() {
    let (_directory, path) = start().await;
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(&image_upload(HELD_BODY_BYTES + 1024, 1024))
        .await
        .unwrap();
    sleep(SILENT_BEFORE_WRITING).await;
    let (mut reader, mut writer) = stream.into_split();
    let answer = tokio::spawn(async move {
        let mut received = Vec::new();
        reader.read_to_end(&mut received).await.unwrap_or_default();
        received
    });
    let chunk = vec![b'a'; REFUSED_CHUNK_BYTES];
    for _ in 0..LATE_CHUNKS {
        writer
            .write_all(&chunk)
            .await
            .expect("a client still writing after the cut is not reset");
        sleep(LATE_CHUNK_PAUSE).await;
    }
    drop(writer);
    let answer = timeout(CLOSE_BOUND, answer)
        .await
        .expect("the cut connection closes")
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&answer).to_ascii_lowercase();
    assert!(text.starts_with("http/1.1 408"), "got {text}");
    assert!(
        text.contains("\r\nconnection: close\r\n"),
        "the 408 closes the connection: {text}"
    );
}
