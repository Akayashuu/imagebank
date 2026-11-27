use std::fmt;
use std::io;
use std::path::Path;
use std::time::Duration;

use imagebank_core::Bank;
use imagebank_server::make_private;
use tokio::runtime::Builder;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

use crate::failure::Failure;

const BLOCKING_SHUTDOWN_BOUND: Duration = Duration::from_secs(15);
const MAX_BLOCKING_THREADS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Interrupt,
    Terminate,
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Interrupt => "SIGINT",
            Self::Terminate => "SIGTERM",
        })
    }
}

struct Shutdown {
    interrupt: Signal,
    terminate: Signal,
}

impl Shutdown {
    fn install() -> io::Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
        })
    }

    async fn wait(mut self) {
        let stop = tokio::select! {
            _ = self.interrupt.recv() => Stop::Interrupt,
            _ = self.terminate.recv() => Stop::Terminate,
        };
        tracing::info!(%stop, "stopping, letting open requests finish");
    }
}

pub(crate) const SOCKET_FILE: &str = "imagebank.sock";

pub(crate) fn install_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .with_writer(io::stderr)
        .init();
}

pub(crate) fn run(bank: Bank, socket: &Path) -> Result<(), Failure> {
    let runtime = Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .build()
        .map_err(Failure::Runtime)?;
    let outcome = runtime.block_on(async {
        let shutdown = Shutdown::install().map_err(Failure::Runtime)?;
        if socket.parent() == Some(bank.root()) && make_private(bank.root())? {
            tracing::info!(data = %bank.root().display(), "set the bank directory to owner-only (0700)");
        }
        let listener = imagebank_server::bind(socket).await?;
        let health = imagebank_server::bind_health(&imagebank_server::health_path(socket)).await?;
        tracing::info!(socket = %socket.display(), data = %bank.root().display(), "serving");
        imagebank_server::serve(listener, health, bank, shutdown.wait())
            .await
            .map_err(Failure::Serve)
    });
    runtime.shutdown_timeout(BLOCKING_SHUTDOWN_BOUND);
    outcome
}
