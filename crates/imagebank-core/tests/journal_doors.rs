//! The journal records the door each change came through.

#[path = "support/entries.rs"]
mod entries;
#[path = "support/imports.rs"]
mod imports;
mod support;

use entries::new_entry;
use imagebank_core::{AnnotationChange, Door, SearchQuery};
use imports::{import_options, write_batch};
use support::{bank, owner, png};

#[cfg(test)]
fn note(text: &str) -> AnnotationChange {
    AnnotationChange {
        note: Some(text.to_owned()),
        ..AnnotationChange::default()
    }
}

#[test]
fn each_change_keeps_its_own_door_and_one_without_a_door_has_none() {
    let (_directory, bank) = bank();
    let actor = owner();
    let added = bank
        .add(png(8, 8, 1), &new_entry("crab"), Door::Cli.by(&actor))
        .unwrap();
    bank.annotate(added.id, &note("one"), Door::Http.by(&actor))
        .unwrap();
    bank.annotate(added.id, &note("two"), Door::Mcp.by(&actor))
        .unwrap();
    bank.annotate(added.id, &note("three"), &actor).unwrap();
    let doors: Vec<Option<Door>> = bank
        .history(added.id)
        .unwrap()
        .into_iter()
        .map(|row| row.via)
        .collect();
    assert_eq!(doors, [Some(Door::Cli), Some(Door::Http), Some(Door::Mcp), None]);
}

#[test]
fn an_imported_entry_keeps_the_door_of_its_import() {
    let (_directory, bank) = bank();
    let source = tempfile::tempdir().unwrap();
    write_batch(source.path());
    bank.import(source.path(), &import_options(false), Door::Mcp.by(&owner()))
        .unwrap();
    let page = bank.search(&SearchQuery::default()).unwrap();
    let entry = page.entries.first().unwrap();
    for row in bank.history(entry.id).unwrap() {
        assert_eq!(row.via, Some(Door::Mcp));
    }
}
