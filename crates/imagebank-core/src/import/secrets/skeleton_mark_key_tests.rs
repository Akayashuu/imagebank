use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const MARKED_SKELETON_KEYS: [&str; 9] = [
    "passwor\u{0111}: ",
    "passwor\u{0110}: ",
    "\"passwor\u{0111}\": \"",
    "pw\u{0111}=",
    "passwor\u{0256}: ",
    "secre\u{0167}: ",
    "toke\u{014b}: ",
    "password\u{0282}: ",
    "pass\u{0282}: ",
];

#[test]
fn a_letter_whose_skeleton_keeps_a_mark_reads_as_its_base_letter() {
    let leaking: Vec<String> = MARKED_SKELETON_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}
