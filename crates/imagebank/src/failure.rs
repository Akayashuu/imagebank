use std::io;

use imagebank_core::BankError;
use imagebank_mcp::{McpError, RootError};
use imagebank_server::ServeError;
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum Failure {
    #[error(transparent)]
    Bank(#[from] BankError),
    #[error("--options must be a JSON object")]
    Options(#[source] serde_json::Error),
    #[error("cannot read the --options-file")]
    OptionsFile(#[source] io::Error),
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
    #[error("cannot use an --allow-root")]
    Roots(#[source] RootError),
}

impl Failure {
    pub(crate) fn is_closed_pipe(&self) -> bool {
        match self {
            Self::Write(error) | Self::Mcp(McpError::Write(error)) => {
                error.kind() == io::ErrorKind::BrokenPipe
            }
            Self::Bank(_)
            | Self::Options(_)
            | Self::OptionsFile(_)
            | Self::NoDataDirectory
            | Self::Open(_)
            | Self::Listen(_)
            | Self::Encode(_)
            | Self::Runtime(_)
            | Self::Serve(_)
            | Self::Mcp(_)
            | Self::Roots(_) => false,
        }
    }
}
