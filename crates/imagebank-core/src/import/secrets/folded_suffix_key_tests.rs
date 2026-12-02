use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const FOLDED_SUFFIXED_KEYS: [&str; 12] = [
    "\u{ff50}\u{ff41}\u{ff53}\u{ff53}\u{ff57}\u{ff4f}\u{ff52}\u{ff44}\u{ff53}: ",
    "password\u{ff53}: ",
    "password\u{0455}: ",
    "password\u{017f}: ",
    "password\u{015b}: ",
    "password\u{ff45}\u{ff53}: ",
    "token\u{ff53}: ",
    "secret\u{0455}: ",
    "password\u{00b2}: ",
    "password\u{2082}: ",
    "password\u{2460}: ",
    "pass\u{00b2}=",
];

#[test]
fn a_suffix_that_folds_to_a_plural_letter_or_a_digit_names_a_key() {
    let leaking: Vec<String> = FOLDED_SUFFIXED_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_folded_letter_that_is_not_a_suffix_does_not_name_a_key() {
    for text in ["password\u{ff58}: kept", "password\u{0455}\u{ff58}: kept"] {
        assert_eq!(scrub(text), text);
    }
}
