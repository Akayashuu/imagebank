use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::serve::Listener;
use axum::{Extension, Router};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::UnixStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::sleep;

use crate::progress::{Activity, Watched, stalled};
use crate::socket::SocketListener;

pub(crate) const MAX_CONNECTIONS: usize = 256;
pub(crate) const RESERVED_CONNECTIONS: usize = 8;
pub(crate) const RESERVED_DEADLINE: Duration = Duration::from_secs(2);
pub(crate) const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

async fn admit(
    slots: &Arc<Semaphore>,
    listener: &mut SocketListener,
) -> io::Result<(UnixStream, OwnedSemaphorePermit)> {
    let permit = Arc::clone(slots)
        .acquire_owned()
        .await
        .map_err(io::Error::other)?;
    let (stream, _address) = listener.accept().await;
    Ok((stream, permit))
}

pub(crate) async fn run(
    mut listener: SocketListener,
    mut health: SocketListener,
    router: Router,
    reserved: Router,
    shutdown: impl Future<Output = ()>,
) -> io::Result<()> {
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    let mut health_builder = builder.clone();
    health_builder.http1().keep_alive(false);
    let graceful = GracefulShutdown::new();
    let general = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let reserve = Arc::new(Semaphore::new(RESERVED_CONNECTIONS));
    tokio::pin!(shutdown);
    loop {
        let (stream, permit, service, bounded) = tokio::select! {
            () = &mut shutdown => break,
            admitted = admit(&general, &mut listener) => {
                let (stream, permit) = admitted?;
                (stream, permit, router.clone(), false)
            }
            admitted = admit(&reserve, &mut health) => {
                let (stream, permit) = admitted?;
                (stream, permit, reserved.clone(), true)
            }
        };
        let activity = Activity::new();
        let service = service.layer(Extension(activity.clone()));
        let serving = if bounded {
            health_builder.clone()
        } else {
            builder.clone()
        };
        let connection = serving
            .serve_connection_with_upgrades(
                TokioIo::new(Watched::new(stream, activity.clone(), permit)),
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
                    tracing::debug!("health connection outlived its deadline, closed");
                }
            }
        });
    }
    graceful.shutdown().await;
    Ok(())
}
