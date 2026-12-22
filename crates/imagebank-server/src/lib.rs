//! The HTTP JSON API of the image bank, for the desktop plugin and any local tool.
//!
//! It listens on a Unix socket inside the data directory, closed to every
//! other account, and refuses any connection whose peer runs as another
//! user. It has no authentication: the account that runs the server is
//! the only one that can reach it. Every route calls
//! [`imagebank_core::Bank`] inside `spawn_blocking`, since `SQLite` and
//! file I/O block.
//!
//! ```no_run
//! use imagebank_core::Bank;
//!
//! # async fn start() -> Result<(), Box<dyn std::error::Error>> {
//! let bank = Bank::open("/tmp/bank")?;
//! let socket = std::path::Path::new("/tmp/bank/imagebank.sock");
//! let listener = imagebank_server::bind(socket).await?;
//! let health = imagebank_server::bind_health(&imagebank_server::health_path(socket)).await?;
//! imagebank_server::serve(listener, health, bank, std::future::pending()).await?;
//! # Ok(())
//! # }
//! ```

mod error;
mod field_path;
mod guard;
mod progress;
mod range;
mod routes;
mod search;
mod socket;
mod transport;
mod upload;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use imagebank_core::Bank;
use thiserror::Error;

use routes::health_router;
pub use routes::{MAX_BODY_BYTES, router};
pub use socket::{SocketListener, bind, bind_health, health_path, make_private};

/// Why the server could not start.
#[derive(Debug, Error)]
pub enum ServeError {
    /// The directory of the socket is open to other accounts or not this account's.
    #[error("{} must belong to this account and be closed to others (mode 0700)", path.display())]
    OpenDirectory {
        /// The directory of the socket.
        path: PathBuf,
    },
    /// A directory could not be read or made private.
    #[error("cannot prepare the directory {}", path.display())]
    Directory {
        /// The directory.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The path holds a file that is not a socket, which is never replaced.
    #[error("{} exists and is not a socket, refusing to replace it", path.display())]
    NotASocket {
        /// The refused path.
        path: PathBuf,
    },
    /// The socket belongs to another account.
    #[error("{} is a socket of another account", path.display())]
    ForeignSocket {
        /// The refused path.
        path: PathBuf,
    },
    /// Another server accepts connections on the socket.
    #[error("another server already listens on {}", path.display())]
    InUse {
        /// The taken path.
        path: PathBuf,
    },
    /// The socket could not be probed, so it is neither used nor replaced.
    #[error("cannot tell whether a server listens on {}, refusing to replace its socket", path.display())]
    Unclear {
        /// The path that could not be probed.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The socket could not be created or its file prepared.
    #[error("cannot listen on {}", path.display())]
    Socket {
        /// The socket path.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
}

/// Serves the API on `listener` until `shutdown` completes, then lets open requests finish.
///
/// # Errors
///
/// Returns the I/O error that stopped the accept loop.
pub async fn serve(
    listener: SocketListener,
    health: SocketListener,
    bank: Bank,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    transport::run(
        listener,
        health,
        router(Arc::new(bank)),
        health_router(),
        shutdown,
    )
    .await
}
