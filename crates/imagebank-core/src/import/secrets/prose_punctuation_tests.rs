use super::keyed::REDACTED;
use super::prose_break::PROSE_SECRET_WORDS;
use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

const IMPORT_DOC: &str = include_str!("../../../../../docs/import.md");

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const PROSE_AFTER_A_SECRET_WORD: &[&str] = &[
    "a mountain pass, snowy peaks",
    "a mountain pass. Snowy peaks at dawn",
    "the token. A gold coin on a table",
    "keep the secret! a quiet forest",
    "did they pass? a stadium at night",
    "(a mountain pass) at dawn, snowy",
    "[secret], a hidden door",
    "{token} on a desk, soft light",
    "a mountain pass...  snowy peaks",
    "a mountain pass - snowy peaks",
    "a mountain pass -- snowy peaks",
    "a mountain pass\u{2014}snowy peaks",
    "a mountain pass \u{2014} snowy peaks",
    "a mountain pass\u{2015}snowy peaks",
    "a mountain pass\u{2e3a}snowy peaks",
    "she said \"a mountain pass.\" and left",
    "the 'secret' garden, watercolor",
    "a mountain pass\u{ff0c}snowy peaks",
    "\u{5c71}\u{9053} pass\u{3001} snowy peaks",
    "\u{5c71}\u{9053} pass\u{3002} snowy peaks",
    "\u{5c71}\u{9053}pass\u{ff0c}\u{96ea}\u{5cf0}",
    "\u{5c71}\u{9053}pass\u{3002}\u{96ea}\u{5cf0}",
    "a mountain pass \u{2013} snowy peaks",
    "a mountain pass,\nsnowy peaks",
    "a mountain pass.",
    "a mountain pass,",
    "a mountain pass\u{fe50} snowy peaks",
    "a mountain pass\u{fe56} snowy peaks",
];

#[test]
fn a_secret_word_ending_a_sentence_or_a_clause_keeps_the_rest_of_its_line() {
    let changed: Vec<(&str, String)> = PROSE_AFTER_A_SECRET_WORD
        .iter()
        .map(|text| (*text, scrub(text)))
        .filter(|(text, clean)| clean != text)
        .collect();
    assert_eq!(changed, Vec::<(&str, String)>::new());
}

const ASSIGNMENTS: &[&str] = &[
    "pass: Zq7LeakMark",
    "pass=Zq7LeakMark",
    "pass -> Zq7LeakMark",
    "pass => Zq7LeakMark",
    "pass --> Zq7LeakMark",
    "pass,Zq7LeakMark",
    "pass.Zq7LeakMark",
    "pass-Zq7LeakMark",
    "pass- Zq7LeakMark",
    "pass -Zq7LeakMark",
    "-----END PRIVATE KEY----- Zq7LeakMark",
    "pass)Zq7LeakMark",
    "pass.: Zq7LeakMark",
    "pass, \"Zq7LeakMark\"",
    "pass. 'Zq7LeakMark'",
    "pass\u{2014}\"Zq7LeakMark\"",
    "\"pass\", \"Zq7LeakMark\"",
    "(\"user\", \"password\", \"Zq7LeakMark\")",
    "'token', Zq7LeakMark",
    "\"password\": \"Zq7LeakMark\"",
    "\"password\" \"Zq7LeakMark\"",
    "token.value = Zq7LeakMark",
    "pass\u{ff1a}Zq7LeakMark",
    "pass\u{2236} Zq7LeakMark",
    "pass\u{0589} Zq7LeakMark",
    "pass\u{ff1d} Zq7LeakMark",
    "pass\u{2010}Zq7LeakMark",
    "pass\u{fe58}Zq7LeakMark",
    "api\u{2010}key: Zq7LeakMark",
    "private\u{3002}key: Zq7LeakMark",
    "pass, then token: Zq7LeakMark",
    "a mountain pass. Pass: Zq7LeakMark",
    "password: Zq7LeakMark, snowy peaks",
];

#[test]
fn a_secret_word_before_an_assignment_separator_still_loses_its_value() {
    let leaking: Vec<(&str, String)> = ASSIGNMENTS
        .iter()
        .map(|text| (*text, scrub(text)))
        .filter(|(_, clean)| clean.contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<(&str, String)>::new());
}

const QUOTE_MARKS: [(char, char); 16] = [
    ('\u{201c}', '\u{201d}'),
    ('\u{201e}', '\u{201c}'),
    ('\u{201f}', '\u{201d}'),
    ('\u{2018}', '\u{2019}'),
    ('\u{201a}', '\u{2018}'),
    ('\u{201b}', '\u{2019}'),
    ('\u{00ab}', '\u{00bb}'),
    ('\u{00bb}', '\u{00ab}'),
    ('\u{2039}', '\u{203a}'),
    ('\u{ff02}', '\u{ff02}'),
    ('\u{ff07}', '\u{ff07}'),
    ('`', '`'),
    ('\u{300c}', '\u{300d}'),
    ('\u{300e}', '\u{300f}'),
    ('\u{301d}', '\u{301e}'),
    ('\u{ff62}', '\u{ff63}'),
];

#[test]
fn a_quote_of_any_script_after_prose_punctuation_still_opens_a_value() {
    let leaking: Vec<String> = QUOTE_MARKS
        .iter()
        .flat_map(|(open, close)| {
            [", ", " - ", ". ", "\u{3001}", "\u{ff0c}"]
                .map(|punctuation| format!("password{punctuation}{open}{MARKER}{close}"))
        })
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_value_that_is_not_a_plain_word_after_prose_punctuation_is_still_redacted() {
    let leaking: Vec<&str> = [
        "password, Zq7LeakMark",
        "password, zq7leakmark2 Zq7LeakMark",
        "password, sk_live_Zq7LeakMark",
        "password - Zq7LeakMark",
        "password\u{ff0c}Zq7LeakMark",
        "password, : Zq7LeakMark",
        "password, = Zq7LeakMark",
        "password,\n\"Zq7LeakMark\"",
        "password,\nZq7LeakMark",
    ]
    .into_iter()
    .filter(|text| scrub(text).contains(MARKER))
    .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const SECRETS_LATER_IN_THE_CLAUSE: [&str; 16] = [
    "my wifi password, which is Zq7LeakMark&3",
    "password, which is Zq7LeakMark9f8",
    "password - use Zq7LeakMark",
    "password! try Zq7LeakMark",
    "(token) is Zq7LeakMark",
    "password\u{3002}\u{3000}which is Zq7LeakMark",
    "password,\u{2028}hunter Zq7LeakMark",
    "password,\nhunter Zq7LeakMark",
    "password\u{3001}snowy Zq7LeakMark",
    "password\u{2014}snowy Zq7LeakMark",
    "password, which is nice, Zq7LeakMark",
    "password, which is nice. zq7leakmark",
    "a mountain pass, cinematic lighting, 4k Zq7LeakMark",
    "password, snowy\u{2014}Zq7LeakMark",
    "password\u{3001}snowy\u{3001}Zq7LeakMark",
    "pass, a\u{3002}Zq7LeakMark",
];

#[test]
fn a_value_that_is_not_a_plain_word_anywhere_later_in_the_clause_is_still_redacted() {
    let leaking: Vec<(&str, String)> = SECRETS_LATER_IN_THE_CLAUSE
        .iter()
        .map(|text| (*text, scrub(text)))
        .filter(|(_, clean)| clean.to_lowercase().contains(&MARKER.to_lowercase()))
        .collect();
    assert_eq!(leaking, Vec::<(&str, String)>::new());
}

const DOCUMENTED_LATER_IN_THE_CLAUSE: [&str; 5] = [
    "password, which is Tr0ub4dor&3",
    "pass - use x9",
    "a mountain pass, cinematic lighting, 4k",
    "password, which is nice, Zq7",
    "password, correcthorsebatterystaple",
];

#[test]
fn every_documented_secret_later_in_the_clause_loses_the_rest_of_its_line() {
    let kept: Vec<(&str, String)> = DOCUMENTED_LATER_IN_THE_CLAUSE
        .into_iter()
        .map(|text| (text, scrub(text)))
        .filter(|(text, clean)| !clean.ends_with(REDACTED) || !IMPORT_DOC.contains(&format!("`{text}`")))
        .collect();
    assert_eq!(kept, Vec::<(&str, String)>::new());
}

#[test]
fn a_clause_of_plain_words_after_prose_punctuation_keeps_its_line_and_only_its_line_is_read() {
    for text in [
        "a mountain pass, snowy peaks at dawn, soft light",
        "a mountain pass, snowy peaks\nlens: Zq7LeakMark 35mm",
        "a mountain pass, snowy peaks\rlens: Zq7LeakMark 35mm",
        "a mountain pass - It is late, \u{96ea}\u{5cf0} and fog.",
    ] {
        assert_eq!(scrub(text), text);
    }
}

const IDENTIFIER_NAMES: [&str; 16] = [
    "client_secret",
    "db_password",
    "AccountKey",
    "DB_PASSWORD",
    "PASSWORD",
    "Password",
    "api_key",
    "apiKey",
    "access-token",
    "x.token",
    "privatekey",
    "passwd",
    "pwd",
    "mypassword",
    "pass\u{2014}word",
    "$pass",
];

#[test]
fn prose_punctuation_after_an_identifier_name_is_still_a_separator() {
    let leaking: Vec<String> = IDENTIFIER_NAMES
        .iter()
        .flat_map(|name| {
            [
                ", ",
                " - ",
                ". ",
                "! ",
                ") ",
                ",\n",
                "\u{2014}",
                " \u{2014} ",
                "\u{3001}",
                "\u{ff0c}",
            ]
            .map(|punctuation| format!("{name}{punctuation}snowy {MARKER}"))
        })
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

const KEPT_BY_DESIGN: [&str; 5] = [
    "password, hunter",
    "password - hunter",
    "my token. Swordfish",
    "the secret! hunter",
    "(pass) hunter",
];

#[test]
fn every_value_kept_as_prose_by_design_is_kept_and_documented() {
    let redacted: Vec<&str> = KEPT_BY_DESIGN
        .into_iter()
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(redacted, Vec::<&str>::new());
    let undocumented: Vec<&str> = KEPT_BY_DESIGN
        .into_iter()
        .filter(|text| !IMPORT_DOC.contains(&format!("`{text}`")))
        .collect();
    assert_eq!(
        undocumented,
        Vec::<&str>::new(),
        "docs/import.md does not list these leaks"
    );
}

#[test]
fn whitespace_alone_after_a_secret_word_is_still_not_a_separator() {
    assert_eq!(scrub("my db password is hunter2"), "my db password is hunter2");
    assert_eq!(scrub("pass Zq7LeakMark"), "pass Zq7LeakMark");
}

#[test]
fn an_opening_bracket_after_a_secret_word_still_takes_the_rest_of_its_line() {
    assert_eq!(scrub("pass (the ball), stadium"), "pass ([redacted]");
}

#[test]
fn scrubbing_prose_and_assignments_twice_is_the_same_as_once() {
    for text in PROSE_AFTER_A_SECRET_WORD.iter().chain(ASSIGNMENTS) {
        let once = scrub(text);
        assert_eq!(scrub(&once), once, "{text:?}");
    }
}

#[test]
fn a_long_run_of_full_stops_after_a_secret_word_ends_a_sentence_only_before_a_space() {
    let text = format!("pass{} snowy peaks", ".".repeat(4096));
    assert_eq!(scrub(&text), text);
    let joined = format!("pass{}{MARKER}", ".".repeat(4096));
    assert!(!scrub(&joined).contains(MARKER));
}

#[test]
fn a_clause_that_starts_with_a_closing_mark_is_not_prose_on_an_already_measured_line() {
    let text = "a mountain pass, snowy pass\u{3001}\u{3001} peaks";
    assert_eq!(scrub(text), format!("a mountain pass, {REDACTED}"));
}

#[test]
fn a_secret_word_glued_after_an_uncased_letter_is_still_bare() {
    let text = "\u{3042}\u{308a}password\u{3001}snowy";
    assert_eq!(scrub(text), text);
}

#[test]
fn a_letter_only_word_longer_than_fourteen_letters_is_not_prose() {
    let longest = format!("password, {}", "a".repeat(14));
    assert_eq!(scrub(&longest), longest);
    let longer = format!("password, {}", "a".repeat(15));
    assert_eq!(scrub(&longer), "password, [redacted]");
    for text in [
        "password, correcthorsebatterystaple",
        "password, which is correcthorsebatterystaple and more",
        "a mountain pass, snowy\u{2014}correcthorsebatterystaple",
    ] {
        assert!(scrub(text).ends_with(REDACTED), "{text}");
    }
    let photo = "a mountain pass, photorealistic peaks";
    assert_eq!(scrub(photo), photo);
}

#[test]
fn more_than_eight_closing_marks_after_a_word_are_not_prose() {
    let eight = format!("password, hunter{}", ")".repeat(8));
    assert_eq!(scrub(&eight), eight);
    let nine = format!("password, hunter{}", ")".repeat(9));
    assert_eq!(scrub(&nine), "password, [redacted]");
}

#[test]
fn a_letter_after_a_closing_mark_inside_a_word_is_not_prose() {
    assert_eq!(scrub("password, hunter.bob"), "password, [redacted]");
}

const UNSPACED_PROSE_MARKS: [char; 22] = [
    '\u{2014}', '\u{2015}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}', '\u{3001}', '\u{3002}', '\u{3009}',
    '\u{300b}', '\u{300d}', '\u{300f}', '\u{3011}', '\u{ff01}', '\u{ff09}', '\u{ff0c}', '\u{ff0e}',
    '\u{ff1f}', '\u{ff3d}', '\u{ff5d}', '\u{ff61}', '\u{ff63}', '\u{ff64}',
];

#[test]
fn every_unspaced_prose_mark_after_a_secret_word_keeps_its_line() {
    let changed: Vec<String> = UNSPACED_PROSE_MARKS
        .iter()
        .map(|mark| format!("pass{mark}snowy"))
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(changed, Vec::<String>::new());
}

#[test]
fn every_prose_secret_word_ending_a_clause_keeps_its_line() {
    let changed: Vec<String> = PROSE_SECRET_WORDS
        .iter()
        .map(|word| format!("a {word}, snowy peaks"))
        .filter(|text| scrub(text) != *text)
        .collect();
    assert_eq!(changed, Vec::<String>::new());
}
