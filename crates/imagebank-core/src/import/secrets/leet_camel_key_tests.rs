use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const LEET_CAMEL_KEYS: [&str; 8] = [
    "pa$$Value: ",
    "PA$$Value: ",
    "P@$$Value: ",
    "p@$$Id: ",
    "pa$$Hash=",
    "\"pa$$Value\": \"",
    "db_pa$$Value: ",
    "passphras@Value: ",
];

#[test]
fn a_secret_word_ending_in_a_leet_symbol_before_a_camel_word_names_a_key() {
    let leaking: Vec<String> = LEET_CAMEL_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}
