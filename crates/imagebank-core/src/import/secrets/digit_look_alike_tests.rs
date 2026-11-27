use serde_json::{Map, json};

use super::{Findings, strip_object};

const MARKER: &str = "Zq7LeakMark";

fn scrubbed(text: &str) -> String {
    let mut object = Map::new();
    object.insert("description".to_owned(), json!(text));
    let mut findings = Findings::default();
    strip_object(&mut object, &mut findings);
    object["description"].as_str().unwrap_or_default().to_owned()
}

const DIGIT_LOOK_ALIKE_KEYS: &[&str] = &[
    "credentia1s",
    "credentia\u{661}",
    "credentia\u{6f1}s",
    "pass w\u{665}rd",
    "pass w\u{6f5}rd",
    "passw\u{665}rd",
    "pass w0rd",
    "pass w\u{660}rd",
    "pa55word",
    "t0ken",
    "tok3n",
    "p4ssword",
    "passw\u{ff10}rd",
];

#[test]
fn every_digit_look_alike_of_a_secret_word_is_redacted() {
    let leaking: Vec<&str> = DIGIT_LOOK_ALIKE_KEYS
        .iter()
        .copied()
        .filter(|key| scrubbed(&format!("{key}: {MARKER}, next")).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}
