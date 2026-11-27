use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::serve::Listener;
use rustix::net::listen;
use rustix::process::geteuid;
use tokio::net::{UnixListener, UnixStream, unix::SocketAddr};
use tokio::time::sleep;

use crate::ServeError;

const OWNER_ONLY_SOCKET: u32 = 0o600;
const OWNER_ONLY_DIRECTORY: u32 = 0o700;
const PERMISSION_BITS: u32 = 0o777;
const CLOSED_TO_OTHERS: u32 = 0o077;
const ACCEPT_RETRY: Duration = Duration::from_secs(1);
const HEALTH_BACKLOG: i32 = 8;
const HEALTH_SOCKET_NAME: &str = "health.sock";

/// A Unix socket that only the account running the server can connect to.
#[derive(Debug)]
pub struct SocketListener {
    listener: UnixListener,
    path: PathBuf,
    owner: u32,
    identity: FileIdentity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    device: u64,
    inode: u64,
}

impl FileIdentity {
    fn of(metadata: &fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }

    fn at(path: &Path) -> Option<Self> {
        fs::symlink_metadata(path).ok().as_ref().map(Self::of)
    }
}

impl SocketListener {
    /// The path of the socket file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn admits(&self, stream: &UnixStream) -> bool {
        stream
            .peer_cred()
            .is_ok_and(|credentials| is_owner(credentials.uid(), self.owner))
    }
}

impl Drop for SocketListener {
    fn drop(&mut self) {
        if FileIdentity::at(&self.path) != Some(self.identity) {
            return;
        }
        if let Err(error) = fs::remove_file(&self.path) {
            tracing::warn!(path = %self.path.display(), %error, "cannot remove the socket file");
        }
    }
}

impl Listener for SocketListener {
    type Io = UnixStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.listener.accept().await {
                Ok((stream, address)) if self.admits(&stream) => return (stream, address),
                Ok(_) => tracing::warn!("refused a connection from another account"),
                Err(error) => {
                    tracing::error!(%error, "cannot accept a connection");
                    sleep(ACCEPT_RETRY).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

/// Binds the socket at `path`, which must sit in a directory closed to other accounts.
///
/// A stale socket left by an earlier run is replaced; a socket that still accepts
/// connections, another account's socket, or any other file is refused.
///
/// # Errors
///
/// Returns [`ServeError`] when the directory is open to others, the path is taken,
/// or the socket cannot be created.
pub async fn bind(path: &Path) -> Result<SocketListener, ServeError> {
    bind_with_backlog(path, None).await
}

/// Binds the health socket at `path` with a backlog of 8, so a flood waits in a
/// short queue instead of the kernel default.
///
/// # Errors
///
/// Returns [`ServeError`] under the same conditions as [`bind`].
pub async fn bind_health(path: &Path) -> Result<SocketListener, ServeError> {
    bind_with_backlog(path, Some(HEALTH_BACKLOG)).await
}

/// The health socket that sits beside the main socket at `socket`.
pub fn health_path(socket: &Path) -> PathBuf {
    socket.with_file_name(HEALTH_SOCKET_NAME)
}

async fn bind_with_backlog(path: &Path, backlog: Option<i32>) -> Result<SocketListener, ServeError> {
    let owner = geteuid().as_raw();
    check_directory(path, owner)?;
    clear_stale(path, owner).await?;
    let listener = UnixListener::bind(path).map_err(|source| ServeError::Socket {
        path: path.to_owned(),
        source,
    })?;
    if let Some(backlog) = backlog {
        listen(&listener, backlog).map_err(|errno| ServeError::Socket {
            path: path.to_owned(),
            source: io::Error::from(errno),
        })?;
    }
    restrict(path, OWNER_ONLY_SOCKET)?;
    let identity = FileIdentity::at(path).ok_or_else(|| ServeError::Socket {
        path: path.to_owned(),
        source: io::Error::from(io::ErrorKind::NotFound),
    })?;
    Ok(SocketListener {
        listener,
        path: path.to_owned(),
        owner,
        identity,
    })
}

/// Makes `directory` private to its owner, so no other account can reach a socket in it.
///
/// Returns `true` when the mode had to change and `false` when it was already private.
///
/// # Errors
///
/// Returns [`ServeError::Directory`] when its permissions cannot be read or set.
pub fn make_private(directory: &Path) -> Result<bool, ServeError> {
    let directory_error = |source| ServeError::Directory {
        path: directory.to_owned(),
        source,
    };
    let mode = fs::metadata(directory)
        .map_err(directory_error)?
        .permissions()
        .mode()
        & PERMISSION_BITS;
    if mode == OWNER_ONLY_DIRECTORY {
        return Ok(false);
    }
    fs::set_permissions(directory, fs::Permissions::from_mode(OWNER_ONLY_DIRECTORY))
        .map_err(directory_error)?;
    Ok(true)
}

fn is_owner(peer: u32, owner: u32) -> bool {
    peer == owner
}

fn directory_of(path: &Path) -> &Path {
    match path.parent() {
        Some(directory) if !directory.as_os_str().is_empty() => directory,
        _ => Path::new("."),
    }
}

enum Probe {
    Live,
    Stale,
    Unclear(io::Error),
}

fn classify(connect: io::Result<()>) -> Probe {
    match connect {
        Ok(()) => Probe::Live,
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => Probe::Stale,
        Err(error) => Probe::Unclear(error),
    }
}

fn check_directory(path: &Path, owner: u32) -> Result<(), ServeError> {
    let directory = directory_of(path);
    let metadata = fs::metadata(directory).map_err(|source| ServeError::Directory {
        path: directory.to_owned(),
        source,
    })?;
    if metadata.uid() != owner || metadata.permissions().mode() & CLOSED_TO_OTHERS != 0 {
        return Err(ServeError::OpenDirectory {
            path: directory.to_owned(),
        });
    }
    Ok(())
}

async fn clear_stale(path: &Path, owner: u32) -> Result<(), ServeError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(ServeError::Socket {
                path: path.to_owned(),
                source,
            });
        }
    };
    if !metadata.file_type().is_socket() {
        return Err(ServeError::NotASocket {
            path: path.to_owned(),
        });
    }
    if metadata.uid() != owner {
        return Err(ServeError::ForeignSocket {
            path: path.to_owned(),
        });
    }
    match classify(UnixStream::connect(path).await.map(drop)) {
        Probe::Live => {
            return Err(ServeError::InUse {
                path: path.to_owned(),
            });
        }
        Probe::Unclear(source) => {
            return Err(ServeError::Unclear {
                path: path.to_owned(),
                source,
            });
        }
        Probe::Stale => {}
    }
    fs::remove_file(path).map_err(|source| ServeError::Socket {
        path: path.to_owned(),
        source,
    })
}

fn restrict(path: &Path, mode: u32) -> Result<(), ServeError> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|source| ServeError::Socket {
        path: path.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owning_account_is_admitted() {
        assert!(is_owner(1000, 1000));
        assert!(!is_owner(1001, 1000));
        assert!(!is_owner(0, 1000));
    }

    #[test]
    fn only_a_refused_connection_marks_a_socket_as_stale() {
        assert!(matches!(classify(Ok(())), Probe::Live));
        assert!(matches!(
            classify(Err(io::Error::from(io::ErrorKind::ConnectionRefused))),
            Probe::Stale
        ));
        assert!(matches!(
            classify(Err(io::Error::from(io::ErrorKind::WouldBlock))),
            Probe::Unclear(_)
        ));
    }

    #[test]
    fn a_bare_file_name_is_checked_in_the_current_directory() {
        let error = check_directory(Path::new("imagebank.sock"), u32::MAX).unwrap_err();
        assert!(matches!(error, ServeError::OpenDirectory { path } if path == Path::new(".")));
    }
}
