//! Text search reads its casefolded columns, and a page and its total come from one snapshot.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::sync::Arc;
use std::thread;

use imagebank_core::{AnnotationChange, SearchQuery};

use entries::new_entry;
use support::{bank, owner, png};

#[test]
fn a_note_written_after_the_add_is_found_by_text_ignoring_case() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 1), &new_entry("octopus"), &owner()).unwrap();
    let change = AnnotationChange {
        note: Some("Blue CAT".to_owned()),
        ..AnnotationChange::default()
    };
    bank.annotate(added.id, &change, &owner()).unwrap();
    let query = SearchQuery {
        text: Some("blue cat".to_owned()),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&query).unwrap().total, 1);
}

#[test]
fn a_page_holds_as_many_entries_as_its_total_under_a_concurrent_writer() {
    let (_directory, bank) = bank();
    let bank = Arc::new(bank);
    let writer = Arc::clone(&bank);
    let writing = thread::spawn(move || {
        for index in 0..200 {
            let name = format!("entry-{index}");
            writer.add(png(8, 8, 1), &new_entry(&name), &owner()).unwrap();
        }
    });
    let query = SearchQuery {
        limit: 500,
        ..SearchQuery::default()
    };
    for _ in 0..300 {
        let page = bank.search(&query).unwrap();
        assert_eq!(u64::try_from(page.entries.len()).unwrap(), page.total);
    }
    writing.join().unwrap();
}
