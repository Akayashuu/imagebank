use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const FOLDED_PIECE_KEYS: [&str; 13] = [
    "password\u{2474}: ",
    "token\u{2475}: ",
    "password\u{0149}: ",
    "credentia\u{0140}: ",
    "credentia\u{00bc}: ",
    "toke\u{33b1}: ",
    "authorizatio\u{33b1}: ",
    "passwor\u{33c8}: ",
    "passwor\u{1ccd9}: ",
    "bypass\u{2122}: ",
    "bypass\u{2116}: ",
    "password\u{2474}",
    "credentia\u{0140}",
];

#[test]
fn a_key_character_that_folds_to_several_pieces_is_read_piece_by_piece() {
    let leaking: Vec<String> = FOLDED_PIECE_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_symbol_that_folds_to_letters_after_a_plain_word_stays_kept() {
    for text in ["Acme\u{2122}: north", "room \u{2116}: 4"] {
        assert_eq!(scrub(text), text);
    }
}
