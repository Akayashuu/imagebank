//! A search continues from a cursor, and the cursor walk visits each matching entry once, newest first.

#[path = "support/entries.rs"]
mod entries;
mod support;

use imagebank_core::{Bank, BankError, EntryId, SearchQuery};
use tempfile::TempDir;

use entries::new_entry;
use support::{bank, owner, png};

fn filled(count: usize) -> Result<(TempDir, Bank), BankError> {
    let (directory, bank) = bank();
    for index in 0..count {
        let name = format!("entry-{index}");
        bank.add(png(8, 8, 1), &new_entry(&name), &owner())?;
    }
    Ok((directory, bank))
}

fn walk(bank: &Bank, limit: u32, total: u64) -> Result<(Vec<EntryId>, Vec<usize>), BankError> {
    let mut ids = Vec::new();
    let mut page_sizes = Vec::new();
    let mut query = SearchQuery {
        limit,
        ..SearchQuery::default()
    };
    loop {
        let page = bank.search(&query)?;
        let expected_total = query.after.is_none().then_some(total);
        assert_eq!(page.total, expected_total);
        page_sizes.push(page.entries.len());
        ids.extend(page.entries.iter().map(|entry| entry.id));
        match page.next {
            Some(cursor) => query.after = Some(cursor),
            None => break,
        }
    }
    Ok((ids, page_sizes))
}

#[test]
fn a_cursor_walk_visits_every_entry_once_in_the_order_of_one_page() -> Result<(), BankError> {
    let (_directory, bank) = filled(7)?;
    let everything = bank.search(&SearchQuery::default())?;
    let expected: Vec<EntryId> = everything.entries.iter().map(|entry| entry.id).collect();
    let (walked, sizes) = walk(&bank, 3, 7)?;
    assert_eq!(walked, expected);
    assert_eq!(sizes, vec![3, 3, 1]);
    Ok(())
}

#[test]
fn a_full_last_page_is_followed_by_one_empty_page_and_no_cursor() -> Result<(), BankError> {
    let (_directory, bank) = filled(6)?;
    let (walked, sizes) = walk(&bank, 3, 6)?;
    assert_eq!(walked.len(), 6);
    assert_eq!(sizes, vec![3, 3, 0]);
    Ok(())
}

#[test]
fn a_page_that_is_not_full_has_no_next_cursor() -> Result<(), BankError> {
    let (_directory, bank) = filled(2)?;
    let page = bank.search(&SearchQuery::default())?;
    assert_eq!(page.entries.len(), 2);
    assert_eq!(page.next, None);
    Ok(())
}

#[test]
fn only_the_first_page_counts_every_match() -> Result<(), BankError> {
    let (_directory, bank) = filled(7)?;
    let first = bank.search(&SearchQuery {
        limit: 3,
        ..SearchQuery::default()
    })?;
    let after = bank.search(&SearchQuery {
        limit: 3,
        after: first.next,
        ..SearchQuery::default()
    })?;
    assert_eq!(first.total, Some(7));
    assert_eq!(after.total, None);
    assert_eq!(after.entries.len(), 3);
    Ok(())
}
