use serde_json::{Map, Value};

use crate::error::InvalidInput;

/// The most bytes a generation's other parameters hold, serialized as JSON.
pub const MAX_OPTIONS_BYTES: usize = 16 * 1024;
/// The most levels a generation's other parameters nest, the object itself included.
pub const MAX_OPTIONS_DEPTH: usize = 8;
/// The most bytes a generation's prompt or negative prompt holds.
pub const MAX_PROMPT_BYTES: usize = 64 * 1024;
/// The most bytes an entry's source path holds.
pub const MAX_SOURCE_PATH_BYTES: usize = 4 * 1024;
/// The most bytes of free text one search takes.
pub const MAX_SEARCH_TEXT_BYTES: usize = 1024;
/// The most bytes a project description or a collection purpose holds.
pub const MAX_DESCRIPTION_BYTES: usize = 4 * 1024;

pub(crate) fn check_text(field: &'static str, value: &str, max: usize) -> Result<(), InvalidInput> {
    if value.len() > max {
        return Err(InvalidInput::TextTooLong {
            field,
            bytes: value.len(),
            max,
        });
    }
    Ok(())
}

pub(crate) fn check_options(options: &Map<String, Value>) -> Result<(), InvalidInput> {
    let bytes = serde_json::to_vec(options).map_or(usize::MAX, |json| json.len());
    if bytes > MAX_OPTIONS_BYTES {
        return Err(InvalidInput::TextTooLong {
            field: "options",
            bytes,
            max: MAX_OPTIONS_BYTES,
        });
    }
    if levels(options.values().map(nesting)) > MAX_OPTIONS_DEPTH {
        return Err(InvalidInput::OptionsTooDeep {
            max: MAX_OPTIONS_DEPTH,
        });
    }
    Ok(())
}

fn nesting(value: &Value) -> usize {
    match value {
        Value::Array(items) => levels(items.iter().map(nesting)),
        Value::Object(fields) => levels(fields.values().map(nesting)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => 0,
    }
}

fn levels(children: impl Iterator<Item = usize>) -> usize {
    children.max().unwrap_or(0).saturating_add(1)
}
