use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::serve::Listener;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::sync::Semaphore;

use crate::progress::{Activity, Watched, stalled};
use crate::socket::SocketListener;

pub(crate) const MAX_CONNECTIONS: usize = 256;
pub(crate) const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) async fn run(
    mut listener: SocketListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
) -> io::Result<()> {
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    let graceful = GracefulShutdown::new();
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    tokio::pin!(shutdown);
    loop {
        let permit = tokio::select! {
            () = &mut shutdown => break,
            permit = Arc::clone(&slots).acquire_owned() => permit.map_err(io::Error::other)?,
        };
        let accepted = tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, _address) = accepted;
        let activity = Activity::new();
        let connection = builder
            .clone()
            .serve_connection_with_upgrades(
                TokioIo::new(Watched::new(stream, activity.clone())),
                TowerToHyperService::new(router.clone()),
            )
            .into_owned();
        let watcher = graceful.watcher();
        tokio::spawn(async move {
            let _permit = permit;
            tokio::select! {
                result = watcher.watch(connection) => {
                    if let Err(error) = result {
                        tracing::debug!(%error, "connection closed with an error");
                    }
                }
                () = stalled(activity) => tracing::debug!("connection moved no bytes, closed"),
            }
        });
    }
    graceful.shutdown().await;
    Ok(())
}
