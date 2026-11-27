use super::*;

const UPLOAD_BYTES: usize = 1024 * 1024;
const REFUSAL_STATUS: &[u8] = b"HTTP/1.1 404";

#[tokio::test]
async fn a_body_upload_on_the_health_socket_is_refused_404_unread_while_the_general_pool_is_full() {
    let (directory, path) = start().await;
    let mut held = Vec::with_capacity(CONNECTION_CAP);
    for _ in 0..CONNECTION_CAP {
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(b"GET /v1/health HTTP/1.1\r\n").await.unwrap();
        held.push(stream);
    }
    let mut upload = UnixStream::connect(&health_path(&path)).await.unwrap();
    let body = image_upload(UPLOAD_BYTES, UPLOAD_BYTES);
    let _written = timeout(CLOSE_BOUND, upload.write_all(&body)).await;
    let mut status = [0_u8; REFUSAL_STATUS.len()];
    timeout(HEALTH_BOUND, upload.read_exact(&mut status))
        .await
        .expect("the 404 is answered")
        .expect("the 404 is read");
    assert_eq!(&status, REFUSAL_STATUS);
    let mut rest = Vec::new();
    timeout(HEALTH_BOUND, upload.read_to_end(&mut rest))
        .await
        .expect("the refused connection is closed")
        .expect("the refused connection ends");
    drop((held, directory));
}
