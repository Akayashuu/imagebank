use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const NON_LATIN_SUFFIX_KEYS: [&str; 20] = [
    "password\u{a78c}, {}",
    "password\u{a78c}: {}",
    "password\u{a78c} {}",
    "\u{a78c}password\u{a78c}: \u{a78c}{}\u{a78c}",
    "password\u{2cb3}, {}",
    "password\u{2cc7}{}",
    "password\u{0431}: {}",
    "token\u{0431}: {}",
    "pa\u{0586}\u{0586}word: {}",
    "pa\u{0586}\u{0586}Value: {}",
    "password\u{03b8}: {}",
    "password\u{03b8}Value: {}",
    "password\u{02a6}: {}",
    "password\u{00f0}: {}",
    "password\u{044a}: {}",
    "password\u{1d5d}: {}",
    "password\u{1dbf}: {}",
    "secret\u{0431}x=\"{}\"",
    "PASSWORD\u{03b8}: {}",
    "secre\u{3112}\u{4ee4}: {}",
];

#[test]
fn a_letter_that_does_not_fold_to_a_lowercase_latin_letter_after_a_secret_word_names_a_key() {
    let leaking: Vec<String> = NON_LATIN_SUFFIX_KEYS
        .iter()
        .map(|template| template.replace("{}", MARKER))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_letter_that_folds_to_a_lowercase_latin_letter_continues_a_plain_word() {
    for text in [
        "secret\u{0430}ry: north",
        "tok\u{0435}nizer: north",
        "passp\u{043e}rt: 4",
        "secretary: north",
        "SECRETARY: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}
