//! `imagebank`: stores generated images with how they were made and what you think of them.
//!
//! Every command opens the bank in `--data` (or `IMAGEBANK_DATA`, or the
//! user data directory), does its work and prints the result: text by
//! default, one JSON document with `--json`. Diagnostics go to stderr.
//! `serve` runs the HTTP API on a Unix socket and `mcp` the MCP server on stdio.
//! A reader that closes stdout early, like `head`, ends the command quietly.
//!
//! | Exit code | Meaning |
//! |---|---|
//! | 0 | done |
//! | 2 | the command line is wrong, reported by `clap` |
//! | 65 | an input does not parse or breaks a rule |
//! | 66 | a file or an entry does not exist |
//! | 69 | the index stayed locked by another writer |
//! | 73 | the name is already taken |
//! | 74 | reading or writing a file failed |
//! | 78 | the data directory cannot be found or opened, the socket path cannot be used, or an `--allow-root` is not a usable folder |

mod cli;
mod exit;
mod failure;
mod output;
mod serve;
mod session;
mod visible;

use std::process::ExitCode;

use clap::Parser;
use imagebank_core::{Bank, BankError};

use crate::cli::Cli;
use crate::exit::Exit;
use crate::failure::Failure;
use crate::output::Output;
use crate::session::Session;

fn main() -> ExitCode {
    serve::install_logging();
    let cli = Cli::parse();
    let exit = match run(cli) {
        Ok(()) => Exit::Success,
        Err(failure) if failure.is_closed_pipe() => Exit::Success,
        Err(failure) => output::report(&failure).map_or(Exit::IoError, |()| Exit::from(&failure)),
    };
    exit.into()
}

fn run(cli: Cli) -> Result<(), Failure> {
    let root = cli
        .data
        .or_else(Bank::default_root)
        .ok_or(Failure::NoDataDirectory)?;
    let bank = Bank::open(root).map_err(|error| {
        log_open_failure(&error);
        Failure::Open(error)
    })?;
    Session::new(bank, cli.actor, Output::stdout(cli.json)).run(cli.command)
}

fn log_open_failure(error: &BankError) {
    if let BankError::Migration {
        version,
        code,
        extended_code,
    } = error
    {
        tracing::error!(version, code = ?code, extended_code, "cannot migrate the bank");
    }
}
