use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const FOLDED_AWAY: [char; 6] = [
    '\u{200b}', '\u{0301}', '\u{00ad}', '\u{0640}', '\u{200d}', '\u{fe0f}',
];

#[test]
fn a_code_point_the_fold_drops_between_a_secret_word_and_its_camel_word_still_names_a_key() {
    let leaking: Vec<String> = FOLDED_AWAY
        .iter()
        .map(|dropped| format!("password{dropped}Value: {MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_code_point_the_fold_drops_between_a_secret_word_and_its_suffix_still_names_a_key() {
    let leaking: Vec<String> = FOLDED_AWAY
        .iter()
        .flat_map(|dropped| ["2", "s", "山"].map(|suffix| format!("token{dropped}{suffix}: {MARKER}")))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_tatweel_inside_a_secret_word_is_dropped_by_the_fold() {
    let texts =
        ["pa\u{0640}ssword: ", "to\u{0640}ken: ", "secre\u{0640}t="].map(|key| format!("{key}{MARKER}"));
    let leaking: Vec<String> = texts
        .into_iter()
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}
