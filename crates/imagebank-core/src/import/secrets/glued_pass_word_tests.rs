use super::keyed::ORDINARY_PASS_WORDS;
use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

#[test]
fn a_latin_word_glued_before_a_pass_word_names_a_key() {
    let leaking: Vec<String> = [
        "dbpass: ",
        "mypass=",
        "rootpwd: ",
        "adminpassword: ",
        "DBPASS=",
        "userpwd = ",
        "\"rootpass\": ",
        "mailpass\u{ff1a}",
        "dbpasses: ",
        "dbpass2: ",
        "mycompass: ",
        "c0mpass: ",
        "\u{5c71}\u{9053}compass: ",
        "\u{5c71}\u{9053}pass: ",
    ]
    .iter()
    .map(|key| format!("{key}{MARKER}"))
    .filter(|text| scrub(text).contains(MARKER))
    .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn an_ordinary_english_word_ending_in_pass_is_not_a_key() {
    let redacted: Vec<String> = ORDINARY_PASS_WORDS
        .iter()
        .flat_map(|word| {
            [
                format!("{word}: north"),
                format!("{word}es: north"),
                format!("the {word}=north"),
                format!("{}: north", word.to_uppercase()),
            ]
        })
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(redacted, Vec::<String>::new());
}

#[test]
fn the_ordinary_words_include_the_common_ones_and_impasse() {
    for text in [
        "compass: north",
        "bypass: the lock is open",
        "overpass: closed",
        "underpass: wet",
        "trespass: no",
        "surpass: yes",
        "encompass: all",
        "impasse: none",
        "impasses: none",
        "passage: the gold key",
        "passport: blue",
    ] {
        assert_eq!(scrub(text), text);
    }
}
