use super::keyed::REDACTED;
use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

const IMPORT_DOC: &str = include_str!("../../../../../docs/import.md");

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const LETTER_ONLY_SECRETS_AFTER_PROSE_PUNCTUATION: [(&str, &str); 14] = [
    ("password, hunter", "hunter"),
    ("password - hunter", "hunter"),
    ("my token. Swordfish", "swordfish"),
    ("the secret! hunter", "hunter"),
    ("(pass) hunter", "hunter"),
    ("password\u{2014}hunter", "hunter"),
    ("password \u{2014} hunter", "hunter"),
    ("password\u{ff0c}hunter", "hunter"),
    ("password\u{3001}hunter", "hunter"),
    ("password, which is hunter", "hunter"),
    ("pass, hunter", "hunter"),
    ("password... hunter", "hunter"),
    ("token, gold dragon", "dragon"),
    ("\u{3042}\u{308a}password\u{3001}hunter", "hunter"),
];

#[test]
fn a_letter_only_secret_after_a_bare_secret_word_and_prose_punctuation_is_redacted() {
    let leaking: Vec<(&str, String)> = LETTER_ONLY_SECRETS_AFTER_PROSE_PUNCTUATION
        .iter()
        .map(|(text, secret)| (*text, secret, scrub(text)))
        .filter(|(_, secret, clean)| clean.to_lowercase().contains(*secret))
        .map(|(text, _, clean)| (text, clean))
        .collect();
    assert_eq!(leaking, Vec::<(&str, String)>::new());
}

#[test]
fn every_letter_only_secret_after_prose_punctuation_is_documented_as_redacted() {
    let undocumented: Vec<&str> = [
        "password, hunter",
        "password - hunter",
        "my token. Swordfish",
        "the secret! hunter",
        "(pass) hunter",
        "password, which is hunter",
        "pass, hunter",
    ]
    .into_iter()
    .filter(|text| !scrub(text).ends_with(REDACTED) || !IMPORT_DOC.contains(&format!("`{text}`")))
    .collect();
    assert_eq!(undocumented, Vec::<&str>::new());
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
    "a mountain pass \u{2013} snowy peaks",
    "a mountain pass,\nsnowy peaks",
    "a mountain pass\u{fe50} snowy peaks",
    "a mountain pass\u{fe56} snowy peaks",
];

#[test]
fn prose_after_a_secret_word_and_its_punctuation_is_over_redacted_by_design() {
    let kept: Vec<(&str, String)> = PROSE_AFTER_A_SECRET_WORD
        .iter()
        .map(|text| (*text, scrub(text)))
        .filter(|(_, clean)| !clean.ends_with(REDACTED))
        .collect();
    assert_eq!(kept, Vec::<(&str, String)>::new());
}

#[test]
fn the_documented_prose_over_redaction_is_redacted_as_documented() {
    assert_eq!(
        scrub("a mountain pass, snowy peaks"),
        "a mountain pass, [redacted]"
    );
    assert!(IMPORT_DOC.contains("`a mountain pass, snowy peaks` becomes\n`a mountain pass, [redacted]`"));
}

#[test]
fn a_secret_word_ending_the_text_has_no_value_to_redact() {
    for text in ["a mountain pass.", "a mountain pass,", "the secret!"] {
        assert_eq!(scrub(text), text);
    }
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

#[test]
fn prose_punctuation_after_a_secret_word_redacts_only_the_rest_of_its_line() {
    for (text, clean) in [
        (
            "a mountain pass, snowy peaks\nlens: Zq7LeakMark 35mm",
            "a mountain pass, [redacted]\nlens: Zq7LeakMark 35mm",
        ),
        (
            "a mountain pass, snowy peaks\rlens: Zq7LeakMark 35mm",
            "a mountain pass, [redacted]\rlens: Zq7LeakMark 35mm",
        ),
    ] {
        assert_eq!(scrub(text), clean);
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
fn a_long_run_of_full_stops_after_a_secret_word_still_separates_a_value() {
    for text in [
        format!("pass{} snowy peaks", ".".repeat(4096)),
        format!("pass{}{MARKER}", ".".repeat(4096)),
    ] {
        assert!(scrub(&text).ends_with(REDACTED));
    }
}

#[test]
fn every_unspaced_prose_mark_after_a_secret_word_separates_a_value() {
    let kept: Vec<String> = [
        '\u{2014}', '\u{2015}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}', '\u{3001}', '\u{3002}', '\u{3009}',
        '\u{300b}', '\u{300d}', '\u{300f}', '\u{3011}', '\u{ff01}', '\u{ff09}', '\u{ff0c}', '\u{ff0e}',
        '\u{ff1f}', '\u{ff3d}', '\u{ff5d}', '\u{ff61}', '\u{ff63}', '\u{ff64}',
    ]
    .iter()
    .map(|mark| format!("pass{mark}hunter"))
    .filter(|text| scrub(text).contains("hunter"))
    .collect();
    assert_eq!(kept, Vec::<String>::new());
}

#[test]
fn every_bare_secret_word_ending_a_clause_separates_a_value() {
    let kept: Vec<String> = [
        "pass",
        "password",
        "passphrase",
        "secret",
        "token",
        "credential",
        "credentials",
        "authorization",
    ]
    .iter()
    .map(|word| format!("a {word}, hunter"))
    .filter(|text| scrub(text).contains("hunter"))
    .collect();
    assert_eq!(kept, Vec::<String>::new());
}
