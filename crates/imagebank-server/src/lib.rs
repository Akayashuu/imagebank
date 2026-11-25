//! The HTTP JSON API of the image bank, for the desktop plugin and any local tool.
//!
//! It binds loopback addresses only and has no authentication: anything
//! that can reach it already runs as the owner of the bank. Every route
//! calls [`imagebank_core::Bank`] inside `spawn_blocking`, since `SQLite`
//! and file I/O block.
//!
//! ```no_run
//! use std::net::{Ipv4Addr, SocketAddr};
//!
//! use imagebank_core::Bank;
//!
//! # async fn start() -> Result<(), Box<dyn std::error::Error>> {
//! let bank = Bank::open("/tmp/bank")?;
//! let listener = imagebank_server::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 7420))).await?;
//! imagebank_server::serve(listener, bank, std::future::pending()).await?;
//! # Ok(())
//! # }
//! ```

mod error;
mod guard;
mod routes;
mod search;
mod upload;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use imagebank_core::Bank;
use thiserror::Error;
use tokio::net::TcpListener;

pub use routes::{MAX_BODY_BYTES, router};

/// Why the server could not start.
#[derive(Debug, Error)]
pub enum ServeError {
    /// The address is not a loopback address.
    #[error("{address} is not a loopback address, the API has no authentication")]
    NotLoopback {
        /// The refused address.
        address: SocketAddr,
    },
    /// The socket could not be bound.
    #[error("cannot listen on {address}")]
    Bind {
        /// The address.
        address: SocketAddr,
        /// What the system reported.
        source: io::Error,
    },
}

/// Binds `address`, refusing anything but a loopback address.
///
/// # Errors
///
/// Returns [`ServeError::NotLoopback`] for any other address and
/// [`ServeError::Bind`] when the socket cannot be bound.
pub async fn bind(address: SocketAddr) -> Result<TcpListener, ServeError> {
    if !address.ip().is_loopback() {
        return Err(ServeError::NotLoopback { address });
    }
    TcpListener::bind(address)
        .await
        .map_err(|source| ServeError::Bind { address, source })
}

/// Serves the API on `listener` until `shutdown` completes, then lets open requests finish.
///
/// # Errors
///
/// Returns the I/O error that stopped the accept loop.
pub async fn serve(
    listener: TcpListener,
    bank: Bank,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let port = listener.local_addr()?.port();
    axum::serve(listener, router(Arc::new(bank), port))
        .with_graceful_shutdown(shutdown)
        .await
}
