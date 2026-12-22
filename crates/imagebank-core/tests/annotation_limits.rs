//! The annotation limits of the bank, end to end against a real directory.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;
use std::path::Path;
use std::sync::Barrier;
use std::thread;

use entries::new_entry;
use imagebank_core::{
    AnnotationChange, Bank, BankError, InvalidInput, MAX_NOTE_BYTES, MAX_TAGS_PER_CHANGE, MAX_TAGS_PER_ENTRY,
    Slug,
};
use support::{bank, owner, png, slug};

const RACES: usize = 200;

#[test]
fn a_change_over_the_tag_cap_is_refused_and_writes_nothing() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 9), &new_entry("crab"), &owner()).unwrap();
    let tags_add = (0..=MAX_TAGS_PER_CHANGE)
        .map(|index| slug(&format!("tag-{index}")))
        .collect();
    let change = AnnotationChange {
        tags_add,
        ..AnnotationChange::default()
    };
    let error = bank.annotate(added.id, &change, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { count, max })
            if count == MAX_TAGS_PER_CHANGE + 1 && max == MAX_TAGS_PER_CHANGE
    ));
    assert_eq!(bank.history(added.id).unwrap().len(), 1);
    assert_eq!(bank.get(added.id).unwrap().annotation.tags, []);
}

#[test]
fn a_change_at_the_tag_cap_is_applied_in_full() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 10), &new_entry("shell"), &owner()).unwrap();
    let tags_add = (0..MAX_TAGS_PER_CHANGE)
        .map(|index| slug(&format!("tag-{index}")))
        .collect();
    let change = AnnotationChange {
        tags_add,
        ..AnnotationChange::default()
    };
    let annotation = bank.annotate(added.id, &change, &owner()).unwrap();
    assert_eq!(annotation.tags.len(), MAX_TAGS_PER_CHANGE);
    assert_eq!(bank.history(added.id).unwrap().len(), 1 + MAX_TAGS_PER_CHANGE);
}

#[test]
fn a_note_over_the_limit_is_refused_and_one_at_the_limit_is_kept() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 11), &new_entry("squid"), &owner()).unwrap();
    let too_long = AnnotationChange {
        note: Some("n".repeat(MAX_NOTE_BYTES + 1)),
        ..AnnotationChange::default()
    };
    let error = bank.annotate(added.id, &too_long, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::NoteTooLong { bytes, max })
            if bytes == MAX_NOTE_BYTES + 1 && max == MAX_NOTE_BYTES
    ));
    assert_eq!(bank.history(added.id).unwrap().len(), 1);
    let at_limit = AnnotationChange {
        note: Some("n".repeat(MAX_NOTE_BYTES)),
        ..AnnotationChange::default()
    };
    let annotation = bank.annotate(added.id, &at_limit, &owner()).unwrap();
    assert_eq!(annotation.note.len(), MAX_NOTE_BYTES);
}

#[test]
fn an_upload_over_the_tag_cap_is_refused_and_stores_nothing() {
    let (_directory, bank) = bank();
    let mut entry = new_entry("ferret");
    entry.annotation = AnnotationChange {
        tags_add: (0..=MAX_TAGS_PER_CHANGE)
            .map(|index| slug(&format!("tag-{index}")))
            .collect(),
        ..AnnotationChange::default()
    };
    let error = bank.add(png(8, 8, 12), &entry, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { count, max })
            if count == MAX_TAGS_PER_CHANGE + 1 && max == MAX_TAGS_PER_CHANGE
    ));
    bank.add(png(8, 8, 12), &new_entry("ferret"), &owner()).unwrap();
}

#[test]
fn a_note_if_empty_is_written_once_and_leaves_a_held_note_alone() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 21), &new_entry("newt"), &owner()).unwrap();
    let proposed = |text: &str| AnnotationChange {
        note_if_empty: Some(text.to_owned()),
        ..AnnotationChange::default()
    };
    assert!(!proposed("first").is_empty());
    let written = bank.annotate(added.id, &proposed("first"), &owner()).unwrap();
    assert_eq!(written.note, "first");
    let kept = bank.annotate(added.id, &proposed("second"), &owner()).unwrap();
    assert_eq!(kept.note, "first");
    assert_eq!(bank.history(added.id).unwrap().len(), 2);
}

#[test]
fn a_note_if_empty_never_replaces_a_note_another_opening_of_the_bank_writes_at_the_same_time() {
    let (directory, ours) = bank();
    let theirs = Bank::open(directory.path().join("data")).unwrap();
    let added = ours.add(png(8, 8, 23), &new_entry("frog"), &owner()).unwrap();
    let clear = AnnotationChange {
        note: Some(String::new()),
        ..AnnotationChange::default()
    };
    let written = AnnotationChange {
        note: Some("written".to_owned()),
        ..AnnotationChange::default()
    };
    let proposed = AnnotationChange {
        note_if_empty: Some("proposed".to_owned()),
        ..AnnotationChange::default()
    };
    let lost = (0..RACES)
        .filter(|_| {
            ours.annotate(added.id, &clear, &owner()).unwrap();
            let barrier = Barrier::new(2);
            thread::scope(|scope| {
                for (bank, change) in [(&ours, &written), (&theirs, &proposed)] {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        bank.annotate(added.id, change, &owner()).unwrap();
                    });
                }
            });
            ours.get(added.id).unwrap().annotation.note != "written"
        })
        .count();
    assert_eq!(lost, 0);
}

#[test]
fn a_note_if_empty_is_bounded_and_never_goes_with_a_note() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 22), &new_entry("toad"), &owner()).unwrap();
    let too_long = AnnotationChange {
        note_if_empty: Some("n".repeat(MAX_NOTE_BYTES + 1)),
        ..AnnotationChange::default()
    };
    assert!(matches!(
        bank.annotate(added.id, &too_long, &owner()).unwrap_err(),
        BankError::Input(InvalidInput::NoteTooLong { .. })
    ));
    let both = AnnotationChange {
        note: Some("one".to_owned()),
        note_if_empty: Some("two".to_owned()),
        ..AnnotationChange::default()
    };
    assert!(matches!(
        bank.annotate(added.id, &both, &owner()).unwrap_err(),
        BankError::Input(InvalidInput::TwoNotes)
    ));
    assert_eq!(bank.history(added.id).unwrap().len(), 1);
}

#[test]
fn an_upload_over_the_note_limit_is_refused() {
    let (_directory, bank) = bank();
    let mut entry = new_entry("otter");
    entry.annotation = AnnotationChange {
        note: Some("n".repeat(MAX_NOTE_BYTES + 1)),
        ..AnnotationChange::default()
    };
    let error = bank.add(png(8, 8, 13), &entry, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::NoteTooLong { .. })
    ));
}

#[test]
fn a_change_that_takes_an_entry_over_its_tag_cap_is_refused() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 14), &new_entry("gecko"), &owner()).unwrap();
    for round in 0..MAX_TAGS_PER_ENTRY / MAX_TAGS_PER_CHANGE {
        let change = AnnotationChange {
            tags_add: (0..MAX_TAGS_PER_CHANGE)
                .map(|index| slug(&format!("round-{round}-tag-{index}")))
                .collect(),
            ..AnnotationChange::default()
        };
        bank.annotate(added.id, &change, &owner()).unwrap();
    }
    let crossing = AnnotationChange {
        tags_add: vec![slug("one-too-many")],
        ..AnnotationChange::default()
    };
    let error = bank.annotate(added.id, &crossing, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTagsOnEntry { count, max })
            if count == MAX_TAGS_PER_ENTRY + 1 && max == MAX_TAGS_PER_ENTRY
    ));
    assert_eq!(
        bank.get(added.id).unwrap().annotation.tags.len(),
        MAX_TAGS_PER_ENTRY
    );
}

#[test]
fn removing_one_tag_keeps_the_others_and_adds_land() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 15), &new_entry("newt"), &owner()).unwrap();
    let tags = |names: &[&str]| AnnotationChange {
        tags_add: names.iter().map(|name| slug(name)).collect(),
        ..AnnotationChange::default()
    };
    bank.annotate(added.id, &tags(&["alpha", "beta", "gamma"]), &owner())
        .unwrap();
    let removal = AnnotationChange {
        tags_remove: vec![slug("beta")],
        ..AnnotationChange::default()
    };
    bank.annotate(added.id, &removal, &owner()).unwrap();
    let annotation = bank
        .annotate(added.id, &tags(&["delta", "alpha"]), &owner())
        .unwrap();
    let names: Vec<&str> = annotation.tags.iter().map(Slug::as_str).collect();
    assert_eq!(names, ["alpha", "delta", "gamma"]);
}

fn files_under(directory: &Path) -> usize {
    fs::read_dir(directory).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| {
                let child = entry.path();
                if child.is_dir() { files_under(&child) } else { 1 }
            })
            .sum()
    })
}

#[test]
fn an_add_over_the_tag_cap_writes_no_blob() {
    let (directory, bank) = bank();
    let mut entry = new_entry("otter");
    entry.annotation.tags_add = (0..257).map(|index| slug(&format!("tag-{index}"))).collect();
    let error = bank.add(png(8, 8, 16), &entry, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { .. })
    ));
    assert_eq!(files_under(&directory.path().join("data").join("blobs")), 0);
}
