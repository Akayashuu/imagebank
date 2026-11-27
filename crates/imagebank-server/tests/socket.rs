//! The owner-only Unix socket the server listens on, through the real listener.

use std::fs;
use std::future::pending;
use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};

use imagebank_core::Bank;
use imagebank_server::{ServeError, bind, bind_health, health_path, make_private, serve};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::spawn;

const MODE_MASK: u32 = 0o777;

fn socket_in(directory: &TempDir) -> PathBuf {
    directory.path().join("imagebank.sock")
}

fn private_socket_in(directory: &TempDir) -> io::Result<PathBuf> {
    make_private(directory.path()).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(socket_in(directory))
}

fn mode_of(path: &Path) -> io::Result<u32> {
    Ok(fs::metadata(path)?.permissions().mode() & MODE_MASK)
}

#[tokio::test]
async fn a_client_over_the_socket_is_served() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let listener = bind(&path).await.unwrap();
    let health = bind_health(&health_path(&path)).await.unwrap();
    let server = spawn(serve(listener, health, bank, pending()));
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream
        .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    server.abort();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
}

#[tokio::test]
async fn the_socket_file_is_owner_only() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    let _listener = bind(&path).await.unwrap();
    assert_eq!(mode_of(&path).unwrap(), 0o600);
}

#[tokio::test]
async fn the_socket_file_goes_when_the_listener_stops() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    let listener = bind(&path).await.unwrap();
    drop(listener);
    assert!(!path.exists());
}

#[tokio::test]
async fn a_stale_socket_left_by_an_earlier_run_is_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    drop(StdUnixListener::bind(&path).unwrap());
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
    let listener = bind(&path).await.unwrap();
    drop(listener);
}

#[tokio::test]
async fn a_socket_that_still_accepts_connections_is_not_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    let _live = bind(&path).await.unwrap();
    let refused = bind(&path).await.unwrap_err();
    assert!(matches!(refused, ServeError::InUse { .. }));
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
}

#[tokio::test]
async fn a_regular_file_at_the_path_is_refused_and_kept() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    fs::write(&path, b"keep me").unwrap();
    let refused = bind(&path).await.unwrap_err();
    assert!(matches!(refused, ServeError::NotASocket { .. }));
    assert_eq!(fs::read(&path).unwrap(), b"keep me");
}

#[tokio::test]
async fn a_socket_in_a_directory_open_to_others_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let refused = bind(&socket_in(&directory)).await.unwrap_err();
    assert!(matches!(refused, ServeError::OpenDirectory { .. }));
}

#[tokio::test]
async fn making_a_directory_private_closes_it_to_others() {
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o755)).unwrap();
    make_private(directory.path()).unwrap();
    assert_eq!(mode_of(directory.path()).unwrap(), 0o700);
    let _listener = bind(&socket_in(&directory)).await.unwrap();
}

#[tokio::test]
async fn dropping_a_listener_keeps_a_socket_another_one_bound_at_its_path() {
    let directory = tempfile::tempdir().unwrap();
    let path = private_socket_in(&directory).unwrap();
    let first = bind(&path).await.unwrap();
    fs::remove_file(&path).unwrap();
    let _second = bind(&path).await.unwrap();
    drop(first);
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
}

#[tokio::test]
async fn making_a_directory_private_reports_whether_it_changed_its_mode() {
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(make_private(directory.path()).unwrap());
    assert!(!make_private(directory.path()).unwrap());
}
