use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const SUFFIXED_SECRET_KEYS: [&str; 24] = [
    "password2: ",
    "password1=",
    "pass1=",
    "token2: ",
    "pwd42 = ",
    "passwords: ",
    "secrets: ",
    "tokens = ",
    "passes: ",
    "credentials2: ",
    "PASSWORDS: ",
    "tokens2: ",
    "SecretKey=",
    "\"secretKey\": ",
    "\"SecretString\": ",
    "passwordConfirm=",
    "\"passwordConfirmation\": ",
    "\"tokenValue\": ",
    "\"apiKeyValue\": ",
    "token2Value: ",
    "my passwordHash_v2: ",
    "secretkey: ",
    "secret key: ",
    "private keys: ",
];

#[test]
fn a_secret_word_with_a_digit_plural_or_camel_case_suffix_names_a_key() {
    let leaking: Vec<String> = SUFFIXED_SECRET_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_compound_secret_name_names_a_key_in_one_word_or_spaced() {
    let leaking: Vec<String> = ["secret", "api", "private", "access"]
        .iter()
        .flat_map(|first| ["", " ", "_", "-"].map(|joiner| format!("{first}{joiner}key: {MARKER}")))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_lowercase_suffix_that_is_not_a_plural_does_not_name_a_key() {
    for text in [
        "tokenizer: bpe",
        "secretary: Ann",
        "passport: blue",
        "passwordless: true",
        "passage: the gold key",
        "passengers: four",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_suffixed_secret_word_does_not_reach_past_the_next_word() {
    for text in [
        "the tokens are minted here, then shipped",
        "a passwordManager daily, nothing more",
        "my password2 note, nothing more",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_suffixed_secret_word_before_spaces_and_a_separator_still_names_a_key() {
    for text in [format!("tokens   = {MARKER}"), format!("SecretKey : {MARKER}")] {
        assert!(!scrub(&text).contains(MARKER), "{text:?}");
    }
}

#[test]
fn a_plural_secret_word_before_a_count_loses_the_count_by_design() {
    assert_eq!(scrub("max_tokens=256"), "max_tokens=[redacted]");
}
