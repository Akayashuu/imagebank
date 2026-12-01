use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const SUFFIXED_ORDINARY_KEYS: [&str; 13] = [
    "bypass2: ",
    "compass1: ",
    "surpassValue: ",
    "bypassToken=",
    "COMPASSValue: ",
    "compass\u{5c71}: ",
    "compass\u{00b2}: ",
    "bypass2s: ",
    "compasses2: ",
    "bypassesValue: ",
    "bypasses\u{5c71}: ",
    "COMPASSESValue: ",
    "compassesId: ",
];

#[test]
fn an_ordinary_word_or_its_plural_glued_to_a_digit_a_camel_word_or_an_unspaced_letter_names_a_key() {
    let leaking: Vec<String> = SUFFIXED_ORDINARY_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn an_ordinary_word_and_its_plurals_stay_kept() {
    for text in [
        "bypass: on",
        "bypasses: two",
        "compasses: north",
        "COMPASSES: north",
        "surpasses: yes",
        "trespasses: none",
        "bypass_mode: on",
    ] {
        assert_eq!(scrub(text), text);
    }
}
