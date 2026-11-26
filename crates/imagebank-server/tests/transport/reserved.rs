use super::*;

const UPLOAD_BYTES: usize = 1024 * 1024;
const REFUSAL_STATUS: &[u8] = b"HTTP/1.1 503";

#[tokio::test]
async fn a_body_upload_on_a_reserved_slot_is_read_and_answered_503_while_the_general_pool_is_full() {
    let (_directory, path) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut upload = UnixStream::connect(&path).await.unwrap();
    let body = image_upload(UPLOAD_BYTES, UPLOAD_BYTES);
    timeout(CLOSE_BOUND, upload.write_all(&body))
        .await
        .expect("the upload is read to its end")
        .expect("the upload is read to its end, not reset");
    let mut status = [0_u8; REFUSAL_STATUS.len()];
    timeout(HEALTH_BOUND, upload.read_exact(&mut status))
        .await
        .expect("the 503 is answered")
        .expect("the 503 is read");
    assert_eq!(&status, REFUSAL_STATUS);
    drop(held);
}
