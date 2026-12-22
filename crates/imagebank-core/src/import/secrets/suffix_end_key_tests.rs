use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

fn leaking(texts: &[String]) -> Vec<String> {
    texts
        .iter()
        .filter(|text| scrub(text).contains(MARKER))
        .cloned()
        .collect()
}

#[test]
fn a_separator_after_a_secret_suffix_carries_the_secret_to_the_rest_of_the_word() {
    let texts = [
        "password2_name: ",
        "passwords-x: ",
        "tokens.value: ",
        "secret2_v: ",
    ]
    .map(|key| format!("{key}{MARKER}"));
    assert_eq!(leaking(&texts), Vec::<String>::new());
}

#[test]
fn a_non_letter_folded_out_of_a_character_after_a_secret_suffix_names_a_key() {
    let texts = [
        "password2\u{00bd}: ",
        "pass1\u{00bd}x=",
        "\"password2\u{00bd}1\": \"",
    ]
    .map(|key| format!("{key}{MARKER}"));
    assert_eq!(leaking(&texts), Vec::<String>::new());
}

#[test]
fn whitespace_inside_a_quoted_key_after_a_secret_suffix_still_names_the_key() {
    let texts = [
        format!("\"password2 \": {MARKER}"),
        format!("{{\"passwords \": \"{MARKER}\"}}"),
        format!("'tokens\t': {MARKER}"),
        format!("\"pass1\u{00a0}\": {MARKER}"),
        format!("\"secret2 \"={MARKER}"),
    ];
    assert_eq!(leaking(&texts), Vec::<String>::new());
}

#[test]
fn a_separator_look_alike_after_a_space_does_not_drop_the_suffix_before_it() {
    let texts = [
        "password2 \u{02cd}: ",
        "passwords \u{02cd}: ",
        "PASSWORD\u{0410} \u{02cd}: ",
        "tokens \u{30fc} \u{02cd}: ",
        "password2 \u{02cd}name: ",
    ]
    .map(|key| format!("{key}{MARKER}"));
    assert_eq!(leaking(&texts), Vec::<String>::new());
}

#[test]
fn a_word_after_a_space_drops_the_suffix_before_it() {
    for text in [
        "password2 note: north",
        "passwords note: north",
        "passwords \u{02cd}note: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}
