use super::{Redaction, scrub_text};

const GLUES: [char; 5] = ['\u{200d}', '\u{200c}', '\u{301}', '\u{fe0f}', '\u{34f}'];

const TOKENS: [&str; 10] = [
    "ghp_Zq7LeakMark9RtYv9BnKx3Hd",
    "sk-Zq7LeakMark9RtYv9BnKx3Hd",
    "AKIAZQ7LEAKMARK9RTYV",
    "ASIAZQ7LEAKMARK9RTYV",
    "AIzaZq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx",
    "eyJhbGciOiJ.eyJzdWIiOi.Zq7LeakMark9",
    "sk_live_Zq7LeakMark9RtYv",
    "npm_Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc7F",
    "MTA5NzQ2NzM2NjU0NzgwODI2Nw.GhLm7q.Zq7LeakMark9RtYv9BnKx3HdQw4Ez5S",
    "123456789:AAZq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc",
];

fn leaks(text: &str) -> bool {
    scrub_text(text, &mut Redaction::default())
        .to_ascii_lowercase()
        .contains("zq7leakmark")
}

fn leaking_texts(shape: impl Fn(char, &str) -> String) -> Vec<String> {
    GLUES
        .into_iter()
        .flat_map(|glue| TOKENS.map(|token| shape(glue, token)))
        .filter(|text| leaks(text))
        .collect()
}

#[test]
fn a_token_with_a_joiner_or_mark_glued_before_it_is_redacted() {
    let after_a_dash = leaking_texts(|glue, token| format!("use -{glue}{token} now"));
    assert!(after_a_dash.is_empty(), "{after_a_dash:?}");
    let at_a_start = leaking_at_start();
    assert!(at_a_start.is_empty(), "{at_a_start:?}");
}

fn leaking_at_start() -> Vec<String> {
    leaking_texts(|glue, token| format!("{glue}{token}"))
        .into_iter()
        .chain(leaking_texts(|glue, token| format!("\u{1f511}{glue}{token}")))
        .chain(leaking_texts(|glue, token| format!("\"{glue}{token}\"")))
        .collect()
}

#[test]
fn a_token_with_a_joiner_or_mark_glued_after_it_is_redacted() {
    let leaking = leaking_texts(|glue, token| format!("use {token}{glue} now"));
    assert!(leaking.is_empty(), "{leaking:?}");
}

#[test]
fn a_glued_token_after_a_label_is_redacted() {
    let leaking = leaking_texts(|glue, token| format!("key={glue}{token} and token: {glue}{token}"));
    assert!(leaking.is_empty(), "{leaking:?}");
}

#[test]
fn a_glued_character_outside_a_redacted_token_is_kept() {
    assert_eq!(
        scrub_text(
            "use -\u{200d}ghp_Zq7LeakMark9RtYv9BnKx3Hd\u{200d} now",
            &mut Redaction::default()
        ),
        "use -\u{200d}[redacted]\u{200d} now"
    );
}
