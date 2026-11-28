use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const PROSE_AFTER_A_SECRET_WORD: &[&str] = &[
    "a mountain pass, snowy peaks",
    "a mountain pass. Snowy peaks at dawn",
    "a mountain pass, cinematic lighting, 4k",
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
    let text = format!("pass{} {MARKER}", ".".repeat(4096));
    assert_eq!(scrub(&text), text);
    let joined = format!("pass{}{MARKER}", ".".repeat(4096));
    assert!(!scrub(&joined).contains(MARKER));
}
