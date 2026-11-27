//! A refused name says which rule it broke, never the character that broke it.

use imagebank_core::{Actor, EntryName, Slug};

#[test]
fn a_refused_character_is_never_echoed() {
    let slug = "x\u{0416}".parse::<Slug>().unwrap_err().to_string();
    let entry = "a\u{7}b".parse::<EntryName>().unwrap_err().to_string();
    let actor = "a\u{0436}".parse::<Actor>().unwrap_err().to_string();
    assert!(!slug.contains('\u{0416}'), "{slug}");
    assert!(!entry.contains("\\u{7}"), "{entry}");
    assert!(!actor.contains('\u{0436}'), "{actor}");
}
