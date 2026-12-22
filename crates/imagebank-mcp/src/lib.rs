//! The Model Context Protocol server of the image bank, so agents can search, add and review images.
//!
//! It speaks JSON-RPC 2.0, one message per line, over any reader and writer;
//! the `imagebank mcp` command wires it to stdin and stdout. It calls
//! [`imagebank_core::Bank`] directly, so no HTTP server needs to run.
//!
//! ```
//! use imagebank_core::Bank;
//! use imagebank_mcp::{AllowedRoots, McpServer};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let directory = tempfile::tempdir()?;
//! let mut server = McpServer::new(Bank::open(directory.path())?, AllowedRoots::default());
//! let input = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
//! let mut output = Vec::new();
//! server.run(&input[..], &mut output)?;
//! assert_eq!(String::from_utf8(output)?, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
//! # Ok(())
//! # }
//! ```

mod call;
mod catalogue;
mod frame;
mod roots;
mod rpc;

pub use roots::{AllowedRoots, RootError};

use std::io::{self, BufRead, Write};

use imagebank_core::{Actor, Bank, BankError, Door, Slug};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

use crate::frame::{Frame, MAX_MESSAGE_BYTES, read_frame};
use crate::rpc::{
    Answer, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, Reply, Request, RpcError,
};

const LATEST_PROTOCOL: &str = "2025-06-18";
const PROTOCOL_VERSIONS: [&str; 3] = [LATEST_PROTOCOL, "2025-03-26", "2024-11-05"];
const UNKNOWN_CLIENT: &str = "agent:unknown";

/// Why the server stopped before its input ended.
#[derive(Debug, Error)]
pub enum McpError {
    /// The input could not be read.
    #[error("cannot read the client's messages")]
    Read(#[source] io::Error),
    /// A reply could not be written.
    #[error("cannot write to the client")]
    Write(#[source] io::Error),
    /// A reply could not be encoded.
    #[error("cannot encode a reply")]
    Encode(#[source] serde_json::Error),
}

/// One MCP session over a bank.
#[derive(Debug)]
pub struct McpServer {
    bank: Bank,
    roots: AllowedRoots,
    client: Option<Actor>,
}

#[derive(Debug, Deserialize)]
struct InitializeParams {
    #[serde(rename = "protocolVersion")]
    protocol_version: Option<String>,
    #[serde(rename = "clientInfo")]
    client_info: Option<ClientInfo>,
}

#[derive(Debug, Deserialize)]
struct ClientInfo {
    name: String,
}

#[derive(Debug, Deserialize)]
struct CallParams {
    name: String,
    #[serde(default)]
    arguments: Value,
}

fn encoding_error(error: serde_json::Error) -> McpError {
    if error.is_io() {
        McpError::Write(io::Error::from(error))
    } else {
        McpError::Encode(error)
    }
}

impl McpServer {
    /// A session whose writes are journaled as `agent:unknown` until the client says its name.
    ///
    /// Local files are read only when `roots` admits them; the default admits none.
    #[must_use]
    pub const fn new(bank: Bank, roots: AllowedRoots) -> Self {
        Self {
            bank,
            roots,
            client: None,
        }
    }

    /// Answers every message of `input` on `output` until the input ends.
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] when reading, encoding or writing fails; a bad
    /// message is answered with a JSON-RPC error instead.
    pub fn run(&mut self, mut input: impl BufRead, mut output: impl Write) -> Result<(), McpError> {
        let mut line = Vec::new();
        loop {
            let reply = match read_frame(&mut input, &mut line).map_err(McpError::Read)? {
                Frame::End => return Ok(()),
                Frame::Overlong => Some(Reply::answer(
                    Value::Null,
                    Err(RpcError::new(
                        INVALID_REQUEST,
                        format!("a message holds at most {MAX_MESSAGE_BYTES} bytes"),
                    )),
                )),
                Frame::Message if line.trim_ascii().is_empty() => None,
                Frame::Message => self.handle(&line),
            };
            if let Some(mut reply) = reply {
                reply.write_to(&mut output)?;
                writeln!(output).map_err(McpError::Write)?;
                output.flush().map_err(McpError::Write)?;
            }
        }
    }

    fn handle(&mut self, line: &[u8]) -> Option<Reply> {
        let request: Request = match serde_json::from_slice::<Value>(line) {
            Err(_) => {
                return Some(Reply::answer(
                    Value::Null,
                    Err(RpcError::new(PARSE_ERROR, "the message is not valid JSON")),
                ));
            }
            Ok(message) => match serde_json::from_value(message) {
                Ok(request) => request,
                Err(_) => {
                    return Some(Reply::answer(
                        Value::Null,
                        Err(RpcError::new(
                            INVALID_REQUEST,
                            "the message is not a JSON-RPC request",
                        )),
                    ));
                }
            },
        };
        let id = request.id?;
        if id.is_null() {
            return Some(Reply::answer(
                Value::Null,
                Err(RpcError::new(INVALID_REQUEST, "a request id must not be null")),
            ));
        }
        if request.jsonrpc != "2.0" {
            return Some(Reply::answer(
                id,
                Err(RpcError::new(INVALID_REQUEST, "jsonrpc must be \"2.0\"")),
            ));
        }
        Some(Reply::answer(id, self.dispatch(&request.method, request.params)))
    }

    fn dispatch(&mut self, method: &str, params: Value) -> Result<Answer, RpcError> {
        match method {
            "initialize" => Ok(Answer::Json(self.initialize(params))),
            "ping" => Ok(Answer::Json(json!({}))),
            "tools/list" => Ok(Answer::Json(catalogue::tools())),
            "tools/call" => {
                let call: CallParams = serde_json::from_value(params).map_err(|_malformed| {
                    RpcError::new(INVALID_PARAMS, "the params do not fit the method")
                })?;
                Ok(self.call_tool(&call.name, call.arguments))
            }
            _unknown => Err(RpcError::new(METHOD_NOT_FOUND, "this server has no such method")),
        }
    }

    fn initialize(&mut self, params: Value) -> Value {
        let params: Option<InitializeParams> = serde_json::from_value(params).ok();
        let requested = params
            .as_ref()
            .and_then(|params| params.protocol_version.as_deref());
        let version = PROTOCOL_VERSIONS
            .iter()
            .find(|known| Some(**known) == requested)
            .copied()
            .unwrap_or(LATEST_PROTOCOL);
        self.client = params
            .and_then(|params| params.client_info)
            .and_then(|client| Slug::normalize(&client.name).ok())
            .and_then(|name| format!("agent:declared:{name}").parse().ok());
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "imagebank", "version": env!("CARGO_PKG_VERSION")},
            "instructions": catalogue::GUIDANCE
        })
    }

    fn call_tool(&self, name: &str, arguments: Value) -> Answer {
        let outcome = self
            .actor()
            .map_err(call::ToolError::from)
            .and_then(|actor| call::call(&self.bank, &self.roots, Door::Mcp.by(&actor), name, arguments));
        match outcome {
            Ok(answer) => answer,
            Err(error) => {
                _ = writeln!(io::stderr().lock(), "{}", failure_line(name, &error));
                Answer::Json(call::failure(&error))
            }
        }
    }

    fn actor(&self) -> Result<Actor, BankError> {
        match &self.client {
            Some(actor) => Ok(actor.clone()),
            None => Ok(UNKNOWN_CLIENT.parse()?),
        }
    }
}

fn failure_line(name: &str, error: &call::ToolError) -> String {
    format!("imagebank-mcp: tool {name:?} failed: {error:?}")
}

#[cfg(test)]
mod tests {
    use super::{call, failure_line};

    #[test]
    fn a_tool_name_with_a_line_break_is_logged_on_one_line() {
        let line = failure_line("bank_add\nimagebank-mcp: forged", &call::ToolError::Outside);
        assert!(!line.contains('\n'));
        assert!(line.contains("bank_add\\nimagebank-mcp: forged"));
    }
}
