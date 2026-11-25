use std::io;

use imagebank_core::BankError;
use imagebank_mcp::McpError;
use imagebank_server::ServeError;
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum Failure {
    #[error(transparent)]
    Bank(#[from] BankError),
    #[error("--options must be a JSON object")]
    Options(#[source] serde_json::Error),
    #[error("no data directory: pass --data or set IMAGEBANK_DATA")]
    NoDataDirectory,
    #[error("cannot open the bank")]
    Open(#[source] BankError),
    #[error(transparent)]
    Listen(#[from] ServeError),
    #[error("cannot write the result")]
    Write(#[from] io::Error),
    #[error("cannot encode the result")]
    Encode(#[source] serde_json::Error),
    #[error("cannot start the async runtime")]
    Runtime(#[source] io::Error),
    #[error("the server stopped")]
    Serve(#[source] io::Error),
    #[error("the MCP session failed")]
    Mcp(#[from] McpError),
}

impl Failure {
    pub(crate) fn is_closed_pipe(&self) -> bool {
        matches!(self, Self::Write(error) if error.kind() == io::ErrorKind::BrokenPipe)
    }
}
