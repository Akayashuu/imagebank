use super::keyed::as_key_symbol;
use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

const DASH_AND_DOT_JOINERS: [char; 15] = [
    '\u{2014}', '\u{2015}', '\u{30fc}', '\u{fe31}', '\u{2e3a}', '\u{2e3b}', '\u{00b7}', '\u{2027}',
    '\u{0589}', '\u{05be}', '\u{1806}', '\u{2e17}', '\u{301c}', '\u{02cd}', '\u{2017}',
];

const READ_AS_COLON_OR_UNDERSCORE: [char; 2] = ['\u{0589}', '\u{2017}'];

const EM_DASHES: [char; 5] = ['\u{2014}', '\u{2015}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}'];

const JOINER_SYMBOLS: [(char, char); 15] = [
    ('\u{00b7}', '.'),
    ('\u{02cd}', '_'),
    ('\u{0589}', '.'),
    ('\u{05be}', '-'),
    ('\u{1806}', '-'),
    ('\u{2014}', '-'),
    ('\u{2015}', '-'),
    ('\u{2017}', '_'),
    ('\u{2027}', '.'),
    ('\u{2e17}', '-'),
    ('\u{2e3a}', '-'),
    ('\u{2e3b}', '-'),
    ('\u{301c}', '-'),
    ('\u{30fc}', '-'),
    ('\u{fe31}', '-'),
];

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

fn code_point(character: char) -> String {
    format!("U+{:04X}", u32::from(character))
}

#[test]
fn a_dash_or_dot_joiner_inside_a_secret_name_does_not_hide_its_value() {
    let leaking: Vec<String> = DASH_AND_DOT_JOINERS
        .iter()
        .flat_map(|joiner| {
            ["api", "access", "private", "account"].map(|head| format!("{head}{joiner}key: {MARKER}, next"))
        })
        .chain(DASH_AND_DOT_JOINERS.map(|joiner| format!("pass{joiner}word = {MARKER}")))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn every_joiner_reads_as_the_symbol_it_looks_like() {
    let wrong: Vec<(String, char)> = JOINER_SYMBOLS
        .into_iter()
        .filter(|(joiner, symbol)| as_key_symbol(*joiner) != *symbol)
        .map(|(joiner, _)| (code_point(joiner), as_key_symbol(joiner)))
        .collect();
    assert_eq!(wrong, Vec::<(String, char)>::new());
}

#[test]
fn an_escaped_em_dash_inside_a_secret_name_does_not_hide_its_value() {
    assert!(!scrub(&format!("api\\u2014key: {MARKER}")).contains(MARKER));
}

#[test]
fn prose_with_em_dashes_after_a_secret_word_keeps_its_line() {
    let changed: Vec<String> = EM_DASHES
        .iter()
        .flat_map(|dash| {
            [
                format!("a mountain pass{dash}snowy peaks at dawn"),
                format!("a mountain pass {dash} snowy peaks at dawn"),
                format!("the secret{dash}a hidden door{dash}glows"),
                format!("a token{dash}gold, round{dash}on a table"),
            ]
        })
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(changed, Vec::<String>::new());
}

#[test]
fn prose_with_a_spaced_joiner_after_a_secret_word_keeps_its_line() {
    let changed: Vec<String> = DASH_AND_DOT_JOINERS
        .iter()
        .filter(|joiner| !joiner.is_alphanumeric() && !READ_AS_COLON_OR_UNDERSCORE.contains(*joiner))
        .map(|joiner| format!("a mountain pass {joiner} snowy peaks"))
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(changed, Vec::<String>::new());
}

#[test]
fn a_spaced_joiner_read_as_a_colon_or_an_underscore_still_separates_a_value() {
    for joiner in READ_AS_COLON_OR_UNDERSCORE {
        let text = format!("pass {joiner} snowy peaks");
        assert_eq!(
            scrub(&text),
            format!("pass {joiner} [redacted]"),
            "{}",
            code_point(joiner)
        );
    }
}

#[test]
fn an_em_dash_before_a_quoted_value_still_separates_it() {
    for dash in EM_DASHES {
        let text = format!("password{dash}\"{MARKER}\"");
        assert!(!scrub(&text).contains(MARKER), "{} {text:?}", code_point(dash));
    }
}

#[test]
fn scrubbing_texts_with_joiners_twice_is_the_same_as_once() {
    for joiner in DASH_AND_DOT_JOINERS {
        for text in [
            format!("api{joiner}key: {MARKER}"),
            format!("a mountain pass{joiner}snowy peaks"),
            format!("a mountain pass {joiner} snowy"),
            format!("pass{joiner}{MARKER}"),
        ] {
            let once = scrub(&text);
            assert_eq!(scrub(&once), once, "{} {text:?}", code_point(joiner));
        }
    }
}
