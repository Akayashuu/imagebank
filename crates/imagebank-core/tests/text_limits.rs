//! The text caps of entries, searches and descriptions, end to end against a real directory.

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use imagebank_core::{
    BankError, InvalidInput, MAX_DESCRIPTION_BYTES, MAX_OPTIONS_BYTES, MAX_OPTIONS_DEPTH, MAX_PROMPT_BYTES,
    MAX_SEARCH_TEXT_BYTES, MAX_SOURCE_PATH_BYTES, NewEntry, SearchQuery,
};
use std::sync::Arc;

use serde_json::{Map, Value};
use support::{bank, owner, png, slug};

fn with_prompt(name: &str, prompt: String) -> NewEntry {
    let mut entry = new_entry(name);
    if let Some(generation) = entry.generation.as_mut() {
        generation.prompt = Some(prompt);
    }
    entry
}

fn too_long(error: &BankError) -> Option<(&'static str, usize)> {
    match error {
        BankError::Input(InvalidInput::TextTooLong { field, max, .. }) => Some((field, *max)),
        BankError::Name(_)
        | BankError::Hash(_)
        | BankError::Image(_)
        | BankError::Input(_)
        | BankError::NotFound(_)
        | BankError::Conflict { .. }
        | BankError::Confusable { .. }
        | BankError::Busy(_)
        | BankError::Held { .. }
        | BankError::Io { .. }
        | BankError::Database { .. }
        | BankError::Migration { .. }
        | BankError::Corrupt { .. }
        | BankError::Integrity { .. }
        | BankError::Refused { .. } => None,
    }
}

#[test]
fn a_prompt_at_the_cap_is_stored_and_one_byte_more_is_refused() {
    let (_directory, bank) = bank();
    let at_cap = with_prompt("one", "p".repeat(MAX_PROMPT_BYTES));
    bank.add(png(8, 8, 1), &at_cap, &owner()).unwrap();
    let over = with_prompt("two", "p".repeat(MAX_PROMPT_BYTES + 1));
    let error = bank.add(png(8, 8, 2), &over, &owner()).unwrap_err();
    assert_eq!(too_long(&error), Some(("prompt", MAX_PROMPT_BYTES)));
}

#[test]
fn a_source_path_at_the_cap_is_stored_and_one_byte_more_is_refused() {
    let (_directory, bank) = bank();
    let mut at_cap = new_entry("one");
    at_cap.source_path = Some("s".repeat(MAX_SOURCE_PATH_BYTES));
    bank.add(png(8, 8, 1), &at_cap, &owner()).unwrap();
    let mut over = new_entry("two");
    over.source_path = Some("s".repeat(MAX_SOURCE_PATH_BYTES + 1));
    let error = bank.add(png(8, 8, 2), &over, &owner()).unwrap_err();
    assert_eq!(too_long(&error), Some(("source path", MAX_SOURCE_PATH_BYTES)));
}

#[test]
fn a_search_text_at_the_cap_is_taken_and_one_byte_more_is_refused() {
    let (_directory, bank) = bank();
    let at_cap = SearchQuery {
        text: Some("t".repeat(MAX_SEARCH_TEXT_BYTES)),
        ..SearchQuery::default()
    };
    bank.search(&at_cap).unwrap();
    let over = SearchQuery {
        text: Some("t".repeat(MAX_SEARCH_TEXT_BYTES + 1)),
        ..SearchQuery::default()
    };
    let error = bank.search(&over).unwrap_err();
    assert_eq!(too_long(&error), Some(("search text", MAX_SEARCH_TEXT_BYTES)));
}

#[test]
fn a_project_description_at_the_cap_is_kept_and_one_byte_more_is_refused() {
    let (_directory, bank) = bank();
    bank.create_project(&slug("enderbot"), &"d".repeat(MAX_DESCRIPTION_BYTES))
        .unwrap();
    let error = bank
        .create_project(&slug("other"), &"d".repeat(MAX_DESCRIPTION_BYTES + 1))
        .unwrap_err();
    assert_eq!(
        too_long(&error),
        Some(("project description", MAX_DESCRIPTION_BYTES))
    );
}

#[cfg(test)]
fn with_options(name: &str, options: Map<String, Value>) -> NewEntry {
    let mut entry = new_entry(name);
    if let Some(generation) = entry.generation.as_mut() {
        generation.options = Arc::new(options);
    }
    entry
}

#[cfg(test)]
fn options_of_bytes(bytes: usize) -> Map<String, Value> {
    const OVERHEAD: usize = r#"{"description":""}"#.len();
    Map::from_iter([(
        "description".to_owned(),
        Value::from(
            "o ".repeat(bytes)
                .chars()
                .take(bytes.saturating_sub(OVERHEAD))
                .collect::<String>(),
        ),
    )])
}

#[cfg(test)]
fn nested(levels: usize) -> Value {
    (1..levels).fold(Value::Array(Vec::new()), |inner, _| Value::Array(vec![inner]))
}

#[test]
fn options_at_the_byte_cap_are_stored_and_one_byte_more_is_refused() {
    let (_directory, bank) = bank();
    let at_cap = with_options("one", options_of_bytes(MAX_OPTIONS_BYTES));
    bank.add(png(8, 8, 1), &at_cap, &owner()).unwrap();
    let over = with_options("two", options_of_bytes(MAX_OPTIONS_BYTES + 1));
    let error = bank.add(png(8, 8, 2), &over, &owner()).unwrap_err();
    assert_eq!(too_long(&error), Some(("options", MAX_OPTIONS_BYTES)));
}

#[test]
fn options_nested_at_the_depth_cap_are_stored_and_one_level_more_is_refused() {
    let (_directory, bank) = bank();
    let at_cap = with_options(
        "one",
        Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH - 1))]),
    );
    bank.add(png(8, 8, 1), &at_cap, &owner()).unwrap();
    let over = with_options(
        "two",
        Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH))]),
    );
    let error = bank.add(png(8, 8, 2), &over, &owner()).unwrap_err();
    assert!(
        matches!(
            error,
            BankError::Input(InvalidInput::OptionsTooDeep { max }) if max == MAX_OPTIONS_DEPTH
        ),
        "{error:?}"
    );
}
