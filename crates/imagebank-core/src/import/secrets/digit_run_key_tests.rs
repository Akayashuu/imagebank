use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const DIGIT_RUN_KEYS: [&str; 13] = [
    "password2fa: ",
    "\"password2fa\": \"",
    "password2x: ",
    "token2b: ",
    "api_token2b: ",
    "pass1a=",
    "pwd2go: ",
    "secret2key: ",
    "password2value: ",
    "token1st: ",
    "passwords2x: ",
    "passw0rd2x: ",
    "bypass2x: ",
];

#[test]
fn a_digit_after_a_secret_word_names_a_key_whatever_follows() {
    let leaking: Vec<String> = DIGIT_RUN_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_lowercase_word_continuing_a_secret_word_stays_kept() {
    for text in [
        "passwordsx: on",
        "tokenizer: bpe",
        "secretary: Ann",
        "passport: blue",
        "compassion: deep",
        "bypass_mode: on",
        "bypasses: two",
    ] {
        assert_eq!(scrub(text), text);
    }
}
