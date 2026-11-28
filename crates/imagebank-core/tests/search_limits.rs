//! The filter caps of a search, end to end against a real directory.

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use imagebank_core::{BankError, InvalidInput, MAX_FILTER_VALUES, SearchQuery, Status};
use support::{bank, owner, png, slug};

fn tags_query(count: usize) -> SearchQuery {
    SearchQuery {
        tags: (0..count).map(|index| slug(&format!("tag-{index}"))).collect(),
        ..SearchQuery::default()
    }
}

fn statuses_query(count: usize) -> SearchQuery {
    SearchQuery {
        statuses: vec![Status::Keep; count],
        ..SearchQuery::default()
    }
}

#[test]
fn a_search_with_tags_at_the_cap_runs() {
    let (_directory, bank) = bank();
    bank.add(png(8, 8, 1), &new_entry("crab"), &owner()).unwrap();
    assert_eq!(
        bank.search(&tags_query(MAX_FILTER_VALUES)).unwrap().total,
        Some(0)
    );
}

#[test]
fn a_search_with_one_tag_over_the_cap_is_refused() {
    let (_directory, bank) = bank();
    let error = bank.search(&tags_query(MAX_FILTER_VALUES + 1)).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyFilters { what: "tags", count, max })
            if count == MAX_FILTER_VALUES + 1 && max == MAX_FILTER_VALUES
    ));
}

#[test]
fn a_search_with_statuses_at_the_cap_runs_and_one_over_is_refused() {
    let (_directory, bank) = bank();
    assert_eq!(
        bank.search(&statuses_query(MAX_FILTER_VALUES)).unwrap().total,
        Some(0)
    );
    let error = bank.search(&statuses_query(MAX_FILTER_VALUES + 1)).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyFilters { what: "statuses", .. })
    ));
}
