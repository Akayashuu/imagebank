use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::serve::Listener;
use axum::{Extension, Router};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::sleep;

use crate::progress::{Activity, Watched, stalled};
use crate::socket::SocketListener;

pub(crate) const MAX_CONNECTIONS: usize = 256;
pub(crate) const RESERVED_CONNECTIONS: usize = 8;
pub(crate) const RESERVED_DEADLINE: Duration = Duration::from_secs(2);
pub(crate) const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

struct Slot {
    _permit: OwnedSemaphorePermit,
    reserved: bool,
}

impl Slot {
    fn is_reserved(&self) -> bool {
        self.reserved
    }
}

async fn take_slot(general: &Arc<Semaphore>, reserved: &Arc<Semaphore>) -> io::Result<Slot> {
    tokio::select! {
        biased;
        permit = Arc::clone(general).acquire_owned() => {
            Ok(Slot { _permit: permit.map_err(io::Error::other)?, reserved: false })
        }
        permit = Arc::clone(reserved).acquire_owned() => {
            Ok(Slot { _permit: permit.map_err(io::Error::other)?, reserved: true })
        }
    }
}

pub(crate) async fn run(
    mut listener: SocketListener,
    router: Router,
    reserved: Router,
    shutdown: impl Future<Output = ()>,
) -> io::Result<()> {
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    let graceful = GracefulShutdown::new();
    let general = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let reserve = Arc::new(Semaphore::new(RESERVED_CONNECTIONS));
    tokio::pin!(shutdown);
    loop {
        let slot = tokio::select! {
            () = &mut shutdown => break,
            slot = take_slot(&general, &reserve) => slot?,
        };
        let accepted = tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, _address) = accepted;
        let activity = Activity::new();
        let bounded = slot.is_reserved();
        let service = if bounded {
            reserved.clone().layer(Extension(activity.clone()))
        } else {
            router.clone().layer(Extension(activity.clone()))
        };
        let connection = builder
            .clone()
            .serve_connection_with_upgrades(
                TokioIo::new(Watched::new(stream, activity.clone(), slot)),
                TowerToHyperService::new(service),
            )
            .into_owned();
        let watcher = graceful.watcher();
        tokio::spawn(async move {
            tokio::select! {
                result = watcher.watch(connection) => {
                    if let Err(error) = result {
                        tracing::debug!(%error, "connection closed with an error");
                    }
                }
                () = stalled(activity) => tracing::debug!("connection moved no bytes, closed"),
                () = sleep(RESERVED_DEADLINE), if bounded => {
                    tracing::debug!("reserved connection outlived its deadline, closed");
                }
            }
        });
    }
    graceful.shutdown().await;
    Ok(())
}
