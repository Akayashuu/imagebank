//! A confusable name is refused on every insert path, including concurrent adds.

use std::sync::Barrier;
use std::thread;

#[path = "support/entries.rs"]
mod entries;
mod support;

use entries::new_entry;
use imagebank_core::{BankError, SearchQuery};
use support::{bank, owner, png};

fn stored(bank: &imagebank_core::Bank) -> Result<Option<u64>, BankError> {
    Ok(bank.search(&SearchQuery::default())?.total)
}

#[test]
fn add_refuses_a_confusable_name_beside_an_existing_one() {
    let (_directory, bank) = bank();
    bank.add(png(8, 8, 1), &new_entry("cop"), &owner()).unwrap();
    assert!(matches!(
        bank.add(png(8, 8, 2), &new_entry("сор"), &owner()),
        Err(BankError::Confusable { .. })
    ));
    assert_eq!(stored(&bank).unwrap(), Some(1));
}

#[test]
fn two_racing_confusable_adds_store_at_most_one() {
    let (_directory, bank) = bank();
    let barrier = Barrier::new(2);
    let outcomes: Vec<bool> = thread::scope(|scope| {
        let handles: Vec<_> = [("cop", 3), ("сор", 4)]
            .into_iter()
            .map(|(name, salt)| {
                let bank = &bank;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    bank.add(png(8, 8, salt), &new_entry(name), &owner()).is_ok()
                })
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap()).collect()
    });
    assert_eq!(outcomes.iter().filter(|stored| **stored).count(), 1);
    assert_eq!(stored(&bank).unwrap(), Some(1));
}

#[test]
fn a_case_variant_beside_an_existing_name_is_refused() {
    let (_directory, bank) = bank();
    bank.add(png(8, 8, 5), &new_entry("cop"), &owner()).unwrap();
    assert!(matches!(
        bank.add(png(8, 8, 6), &new_entry("Cop"), &owner()),
        Err(BankError::Confusable { .. })
    ));
    assert_eq!(stored(&bank).unwrap(), Some(1));
}
