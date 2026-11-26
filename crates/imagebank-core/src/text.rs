use crate::error::InvalidInput;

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
