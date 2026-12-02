use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const REPETITION_MARKS: [char; 11] = [
    '\u{0e46}',
    '\u{0ec6}',
    '\u{1843}',
    '\u{1aa7}',
    '\u{a9cf}',
    '\u{a9e6}',
    '\u{aa70}',
    '\u{aadd}',
    '\u{aaf3}',
    '\u{aaf4}',
    '\u{16f93}',
];

#[test]
fn a_repetition_mark_of_a_script_without_word_spacing_after_a_secret_word_names_a_key() {
    let leaking: Vec<String> = REPETITION_MARKS
        .iter()
        .map(|mark| format!("password{mark}: {MARKER}"))
        .chain([format!("password\u{0e46}s: {MARKER}")])
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_repetition_mark_after_a_plain_word_stays_kept() {
    for text in ["passage\u{0e46}: north", "pass \u{0e46}: north"] {
        assert_eq!(scrub(text), text);
    }
}
