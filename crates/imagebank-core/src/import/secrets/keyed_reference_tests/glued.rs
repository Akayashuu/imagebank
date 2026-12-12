use super::{covers, keyed_spans, reference_spans};

const GLUED_KEY_TEXTS: &[&str] = &[
    "password\u{c544}: hunter",
    "token\u{c548}=hunter",
    "pwd\u{c624}: hunter",
    "password\u{0675}: hunter",
    "password\u{0140}: hunter",
    "password\u{1e9a}: hunter",
    "password\u{a4f2}: hunter",
    "passwords\u{02cd}: hunter",
    "tokens\u{02cd}=hunter",
    "secrets\u{30fc}: hunter",
    "PASSWORD\u{0410}: hunter",
    "password\u{2100}: hunter",
];

#[test]
fn the_scanner_and_the_reference_read_a_confusable_glued_to_a_secret_word_as_a_key() {
    for text in GLUED_KEY_TEXTS {
        let spans = reference_spans(text);
        assert!(
            !spans.is_empty() && covers(&keyed_spans(text), &spans),
            "{text:?}"
        );
    }
}
