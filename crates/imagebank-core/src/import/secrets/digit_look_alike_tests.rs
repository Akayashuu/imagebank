use serde_json::{Map, json};

use super::{Redaction, strip_object};

const MARKER: &str = "Zq7LeakMark";

fn scrubbed(text: &str) -> String {
    let mut object = Map::new();
    object.insert("description".to_owned(), json!(text));
    let mut findings = Redaction::default();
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

const SYMBOL_LOOK_ALIKE_KEYS: &[&str] = &["pa$$word", "p@ssword", "p@$$w0rd", "$ecret"];

const ORDINARY_TEXTS: &[&str] = &[
    "user@passage: here",
    "price: $passable",
    "US$5",
    "user@host",
    "contact: user@host",
    "cost: US$5, paid",
    "total: US$5 and 5 units",
    "mail: me@pa$$ive.org",
    "user@a$passage: here",
];

#[test]
fn every_symbol_look_alike_of_a_secret_word_is_redacted() {
    let leaking: Vec<&str> = SYMBOL_LOOK_ALIKE_KEYS
        .iter()
        .copied()
        .filter(|key| scrubbed(&format!("{key}: {MARKER}, next")).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

#[test]
fn ordinary_text_with_a_dollar_or_an_at_sign_is_not_over_redacted() {
    let changed: Vec<&str> = ORDINARY_TEXTS
        .iter()
        .copied()
        .filter(|text| scrubbed(text) != *text)
        .collect();
    assert_eq!(changed, Vec::<&str>::new());
}

const ONE_AS_L_KEYS: &[&str] = &["cr3dentia1s"];

const ONE_AS_I_KEYS: &[&str] = &["pr1vatekey", "ap1key"];

#[test]
fn a_one_read_as_l_or_as_i_is_redacted_in_a_secret_word() {
    let leaking: Vec<&str> = ONE_AS_L_KEYS
        .iter()
        .chain(ONE_AS_I_KEYS)
        .copied()
        .filter(|key| scrubbed(&format!("{key}: {MARKER}, next")).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const SYMBOL_PREFIXED_PASSWORDS: &[&str] = &[
    "$pass = 'Zq7LeakMark'",
    "$pwd: Zq7LeakMark",
    "@pass: Zq7LeakMark",
    "user@pwd=Zq7LeakMark",
    "my$pass: Zq7LeakMark",
    "$PASS=Zq7LeakMark",
    "a@pwd: Zq7LeakMark",
    "$$pass: Zq7LeakMark",
    "$token: Zq7LeakMark",
    "db@secret=Zq7LeakMark",
];

#[test]
fn a_dollar_or_an_at_sign_before_a_secret_name_does_not_hide_it() {
    let leaking: Vec<&str> = SYMBOL_PREFIXED_PASSWORDS
        .iter()
        .copied()
        .filter(|text| scrubbed(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const ESCAPED_SYMBOL_PREFIXED_PASSWORDS: &[&str] = &[
    "\\u0024pass: Zq7LeakMark",
    "\\u0040pwd=Zq7LeakMark",
    "my\\u0024pass='Zq7LeakMark'",
    "$\\u0070ass: Zq7LeakMark",
    "\\u0024\\u0070\\u0061ss=Zq7LeakMark",
    "\\u0024$pass: Zq7LeakMark",
    "user\\u0040pwd: Zq7LeakMark",
    "x\\u005fpass: Zq7LeakMark",
    "pwd\\u0020: Zq7LeakMark",
];

#[test]
fn an_escaped_dollar_or_at_sign_before_a_secret_name_does_not_hide_it() {
    let leaking: Vec<&str> = ESCAPED_SYMBOL_PREFIXED_PASSWORDS
        .iter()
        .copied()
        .filter(|text| scrubbed(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const SYMBOL_NAME_START_AND_LEET_LETTER: &[&str] = &[
    "@p@ss: Zq7LeakMark",
    "$pa$$: Zq7LeakMark",
    "$p@$$=Zq7LeakMark",
    "@pa$$='Zq7LeakMark'",
    "@p\\u0040ss: Zq7LeakMark",
    "a$pa\\u0024s = Zq7LeakMark",
    "\\u0040p@ss=Zq7LeakMark",
    "$$p@ssword: Zq7LeakMark",
    "@$@pa$$=Zq7LeakMark",
    "key@a$pas\\u0024: Zq7LeakMark",
    "my@a$pa\\u0024s=Zq7LeakMark",
    "auth$a$pa$s = Zq7LeakMark",
    "x@p\u{200b}@\u{200b}$s: Zq7LeakMark",
];

#[test]
fn a_dollar_or_at_sign_both_starting_the_name_and_spelling_a_letter_does_not_hide_it() {
    let leaking: Vec<&str> = SYMBOL_NAME_START_AND_LEET_LETTER
        .iter()
        .copied()
        .filter(|text| scrubbed(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const AT_AS_E_KEYS: &[&str] = &[
    "tok@n",
    "t0k@n",
    "s@cr@t",
    "cr@dential",
    "privat@key",
    "p@ssword",
    "@p@ss",
];

#[test]
fn an_at_sign_read_as_e_or_as_a_is_redacted_in_a_secret_word_in_every_form() {
    let leaking: Vec<String> = AT_AS_E_KEYS
        .iter()
        .flat_map(|key| ['@', '\u{ff20}', '\u{fe6b}'].map(|at| key.replace('@', &at.to_string())))
        .filter(|key| scrubbed(&format!("{key}: {MARKER}, next")).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}
