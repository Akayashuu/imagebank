//! The annotation limits of the bank, end to end against a real directory.

mod support;

use imagebank_core::{AnnotationChange, BankError, InvalidInput, MAX_NOTE_BYTES, MAX_TAGS_PER_CHANGE};
use support::{bank, new_entry, owner, png, slug};

#[test]
fn a_change_over_the_tag_cap_is_refused_and_writes_nothing() {
    let (_directory, bank) = bank();
    let added = bank.add(&png(8, 8, 9), &new_entry("crab"), &owner()).unwrap();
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
    let added = bank.add(&png(8, 8, 10), &new_entry("shell"), &owner()).unwrap();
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
    let added = bank.add(&png(8, 8, 11), &new_entry("squid"), &owner()).unwrap();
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
    let error = bank.add(&png(8, 8, 12), &entry, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::TooManyTags { count, max })
            if count == MAX_TAGS_PER_CHANGE + 1 && max == MAX_TAGS_PER_CHANGE
    ));
    bank.add(&png(8, 8, 12), &new_entry("ferret"), &owner()).unwrap();
}

#[test]
fn an_upload_over_the_note_limit_is_refused() {
    let (_directory, bank) = bank();
    let mut entry = new_entry("otter");
    entry.annotation = AnnotationChange {
        note: Some("n".repeat(MAX_NOTE_BYTES + 1)),
        ..AnnotationChange::default()
    };
    let error = bank.add(&png(8, 8, 13), &entry, &owner()).unwrap_err();
    assert!(matches!(
        error,
        BankError::Input(InvalidInput::NoteTooLong { .. })
    ));
}
