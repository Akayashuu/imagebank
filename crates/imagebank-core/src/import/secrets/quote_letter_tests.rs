use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const LETTERS_THAT_LOOK_LIKE_QUOTES: [char; 5] = ['\u{02bc}', '\u{02b9}', '\u{02c8}', '\u{02ee}', '\u{02bb}'];

const SEPARATORS_AFTER_THE_QUOTE: [&str; 4] = [", ", ": ", "=", "s, "];

#[test]
fn a_letter_that_looks_like_a_quote_after_a_secret_word_separates_a_value() {
    let leaking: Vec<String> = LETTERS_THAT_LOOK_LIKE_QUOTES
        .iter()
        .flat_map(|quote| {
            SEPARATORS_AFTER_THE_QUOTE.map(|separator| format!("my password{quote}{separator}{MARKER}"))
        })
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_secret_word_wrapped_in_letters_that_look_like_quotes_names_a_key() {
    let text = format!("\u{02ee}password\u{02ee}: \u{02ee}{MARKER}\u{02ee}");
    assert!(!scrub(&text).contains(MARKER), "{text:?}");
}

#[test]
fn a_tatweel_after_a_secret_word_is_folded_away() {
    for text in [
        format!("password\u{0640}: {MARKER}"),
        format!("pass\u{0640}word={MARKER}"),
    ] {
        assert!(!scrub(&text).contains(MARKER), "{text:?}");
    }
}

#[test]
fn a_modifier_letter_that_folds_to_a_letter_stays_part_of_the_key() {
    assert_eq!(scrub("password\u{02e1}: kept"), "password\u{02e1}: kept");
    assert_eq!(scrub("password\u{00aa}: kept"), "password\u{00aa}: [redacted]");
}
