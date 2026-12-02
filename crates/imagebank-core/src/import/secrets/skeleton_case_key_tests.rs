use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const CAPITAL_SKELETON_KEYS: [&str; 16] = [
    "secre\u{a4d4}: ",
    "\u{a4d1}assword: ",
    "passwor\u{a4d3}: ",
    "PASSWOR\u{a4d3}: ",
    "\u{a4d1}\u{a4ee}\u{a4e2}\u{a4e2}: ",
    "to\u{a4d7}en: ",
    "secre\u{20ae}: ",
    "passwor\u{15ea}: ",
    "passwor\u{15de}: ",
    "\u{146d}assword: ",
    "secre\u{22a4}: ",
    "secre\u{3112}: ",
    "secre\u{4e05}: ",
    "pa\u{a4e2}\u{a4e2}word: ",
    "\"passwor\u{a4d3}\": \"",
    "api_to\u{a4d7}en=",
];

#[test]
fn a_letter_or_symbol_whose_skeleton_is_a_capital_reads_as_the_lowercase_letter() {
    let leaking: Vec<String> = CAPITAL_SKELETON_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}
