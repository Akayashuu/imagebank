use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const CAPITAL_RUN_KEYS: [&str; 6] = [
    "PASSWORDValue: ",
    "TOKENId: ",
    "APIKEYValue: ",
    "PASSWORDHash: ",
    "SECRETSValue: ",
    "\"PWDHash\": \"",
];

#[test]
fn an_all_caps_secret_word_followed_by_a_camel_word_names_a_key() {
    let leaking: Vec<String> = CAPITAL_RUN_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn an_all_caps_word_that_only_starts_with_a_secret_word_does_not_name_a_key() {
    for text in ["TOKENizer: bpe", "URLValue: kept", "HTTPServer: kept"] {
        assert_eq!(scrub(text), text);
    }
}
