use super::*;

const QUEUED: usize = 16;
const HEALTH_FAST: Duration = Duration::from_millis(100);
const HEALTH_ATTEMPTS: usize = 5;
const HEALTH_HELD_WINDOW: Duration = Duration::from_millis(500);
const STALLED_HEADER: &[u8] = b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\nX-A:";

fn health_socket(directory: &TempDir) -> PathBuf {
    directory.path().join("health.sock")
}

#[cfg(test)]
async fn health_answer(path: &PathBuf) -> String {
    let mut stream = UnixStream::connect(path).await.unwrap();
    stream.write_all(&health_request()).await.unwrap();
    let mut answer = Vec::new();
    timeout(HEALTH_BOUND, stream.read_to_end(&mut answer))
        .await
        .expect("health is answered")
        .unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

#[cfg(test)]
async fn fastest_health_answer(path: &PathBuf) -> Duration {
    let mut fastest = Duration::MAX;
    for _ in 0..HEALTH_ATTEMPTS {
        let started = Instant::now();
        let answer = health_answer(path).await;
        fastest = fastest.min(started.elapsed());
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }
    fastest
}

#[tokio::test]
async fn health_on_its_own_socket_answers_under_100_ms_while_the_main_queue_is_saturated() {
    let (directory, path) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut queued = Vec::with_capacity(QUEUED);
    for _ in 0..QUEUED {
        queued.push(UnixStream::connect(&path).await.unwrap());
    }
    let fastest = fastest_health_answer(&health_socket(&directory)).await;
    assert!(fastest < HEALTH_FAST, "health took {fastest:?} at best");
    drop((held, queued));
}

#[tokio::test]
async fn a_flood_on_the_health_socket_is_bounded_to_its_slots_and_cannot_touch_the_main_socket() {
    let (directory, path) = start().await;
    let health = health_socket(&directory);
    let mut stalled = Vec::with_capacity(RESERVED_CONNECTIONS);
    for _ in 0..RESERVED_CONNECTIONS {
        let mut stream = UnixStream::connect(&health).await.unwrap();
        stream.write_all(STALLED_HEADER).await.unwrap();
        stalled.push(stream);
    }
    let mut ninth = UnixStream::connect(&health).await.unwrap();
    ninth.write_all(&health_request()).await.unwrap();
    let mut early = [0_u8; 1];
    assert!(
        timeout(HEALTH_HELD_WINDOW, ninth.read(&mut early)).await.is_err(),
        "a health connection past the health slots must wait, not be answered"
    );
    let fastest = fastest_health_answer(&path).await;
    assert!(fastest < HEALTH_FAST, "main health took {fastest:?} at best");
    drop((stalled, ninth));
}
