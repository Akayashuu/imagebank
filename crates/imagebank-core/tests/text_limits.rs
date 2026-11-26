//! The text caps of entries, searches and descriptions, end to end against a real directory.

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use imagebank_core::{
    BankError, InvalidInput, MAX_DESCRIPTION_BYTES, MAX_PROMPT_BYTES, MAX_SEARCH_TEXT_BYTES,
    MAX_SOURCE_PATH_BYTES, NewEntry, SearchQuery,
};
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
        | BankError::Database(_)
        | BankError::Corrupt { .. } => None,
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
