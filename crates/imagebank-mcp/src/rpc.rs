use std::fs::File;
use std::io::{self, Write};

use base64::engine::general_purpose::STANDARD;
use base64::write::EncoderWriter;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{McpError, encoding_error};

pub(crate) const PARSE_ERROR: i64 = -32_700;
pub(crate) const INVALID_REQUEST: i64 = -32_600;
pub(crate) const METHOD_NOT_FOUND: i64 = -32_601;
pub(crate) const INVALID_PARAMS: i64 = -32_602;

/// A JSON-RPC request, or a notification when it has no id.
#[derive(Debug, Deserialize)]
pub(crate) struct Request {
    pub(crate) jsonrpc: String,
    #[serde(default, deserialize_with = "present")]
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    #[serde(default)]
    pub(crate) params: Value,
}

fn present<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

/// A JSON-RPC failure answered instead of a result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RpcError {
    pub(crate) code: i64,
    pub(crate) message: String,
}

impl RpcError {
    pub(crate) fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// What a request answers with: a JSON result, or a tool result that carries an image.
#[derive(Debug)]
pub(crate) enum Answer {
    Json(Value),
    Image(ImageReply),
}

/// A tool result: its JSON content items, then one image written as base64 while the reply is streamed.
#[derive(Debug)]
pub(crate) struct ImageReply {
    pub(crate) content: Vec<Value>,
    pub(crate) media_type: &'static str,
    pub(crate) file: File,
}

/// What goes back on stdout for one request.
#[derive(Debug, Serialize)]
pub(crate) struct Reply {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
    #[serde(skip)]
    image: Option<ImageReply>,
}

impl Reply {
    pub(crate) fn answer(id: Value, outcome: Result<Answer, RpcError>) -> Self {
        let (result, error, image) = match outcome {
            Ok(Answer::Json(result)) => (Some(result), None, None),
            Ok(Answer::Image(image)) => (None, None, Some(image)),
            Err(error) => (None, Some(error), None),
        };
        Self {
            jsonrpc: "2.0",
            id,
            result,
            error,
            image,
        }
    }

    pub(crate) fn write_to(&mut self, output: &mut impl Write) -> Result<(), McpError> {
        match &mut self.image {
            None => encode(self, output),
            Some(image) => write_image_reply(&self.id, image, output),
        }
    }
}

fn encode(value: &impl Serialize, output: &mut impl Write) -> Result<(), McpError> {
    serde_json::to_writer(output, value).map_err(encoding_error)
}

fn stream_base64(file: &mut File, output: &mut impl Write) -> Result<(), McpError> {
    let mut encoder = EncoderWriter::new(&mut *output, &STANDARD);
    io::copy(file, &mut encoder).map_err(McpError::Write)?;
    encoder.finish().map_err(McpError::Write)?;
    Ok(())
}

fn write_image_reply(id: &Value, image: &mut ImageReply, output: &mut impl Write) -> Result<(), McpError> {
    write!(output, r#"{{"jsonrpc":"2.0","id":"#).map_err(McpError::Write)?;
    encode(id, output)?;
    write!(output, r#","result":{{"content":["#).map_err(McpError::Write)?;
    for item in &image.content {
        encode(item, output)?;
        write!(output, ",").map_err(McpError::Write)?;
    }
    write!(output, r#"{{"type":"image","data":""#).map_err(McpError::Write)?;
    stream_base64(&mut image.file, output)?;
    write!(
        output,
        r#"","mimeType":"{}"}}],"isError":false}}}}"#,
        image.media_type
    )
    .map_err(McpError::Write)
}
