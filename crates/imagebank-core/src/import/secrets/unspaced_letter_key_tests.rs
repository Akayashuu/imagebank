use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const UNSPACED_LETTERS: [&str; 12] = [
    "\u{3005}",
    "\u{5c71}\u{9053}",
    "\u{30d1}\u{30b9}",
    "\u{3042}",
    "\u{be44}\u{bc00}",
    "\u{0e23}\u{0e2b}",
    "\u{05de}\u{05e4}",
    "\u{0645}\u{0641}",
    "\u{309d}",
    "\u{30fc}",
    "\u{303b}",
    "\u{3031}",
];

const SECRET_WORDS: [&str; 5] = ["pass", "password", "token", "secret", "pwd"];

#[test]
fn a_secret_word_followed_by_a_letter_of_an_unspaced_script_names_a_key() {
    let leaking: Vec<String> = SECRET_WORDS
        .iter()
        .flat_map(|word| UNSPACED_LETTERS.map(|letters| format!("{word}{letters}: {MARKER}")))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn the_unspaced_letters_may_run_on_into_more_of_the_key() {
    for text in [
        format!("password\u{3005}abc: {MARKER}"),
        format!("pass\u{5c71}\u{9053}_name={MARKER}"),
        format!("\"token\u{30d1}\u{30b9}\": {MARKER}"),
        format!("db_pass2\u{5c71}: {MARKER}"),
    ] {
        assert!(!scrub(&text).contains(MARKER), "{text:?}");
    }
}

#[test]
fn an_unspaced_letter_after_whitespace_or_after_a_plain_word_is_not_a_key() {
    for text in [
        "pass \u{5c71}\u{9053}: north",
        "passage\u{5c71}: north",
        "\u{5c71}\u{9053}\u{3005}: north",
        "compass\u{5c71}: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}
