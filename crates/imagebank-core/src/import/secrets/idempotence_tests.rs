use std::cell::Cell;

use super::super::Redaction;
use super::{MAX_REDACTION_PASSES, SETTLE_CAP_HITS, SETTLE_PASSES, scrub_text};

const TOKENS: &[&str] = &[
    "token",
    "secret",
    "password",
    "pass",
    " ",
    ":",
    "=",
    "\"",
    "'",
    ",",
    "\n",
    "[",
    "]",
    "[redacted]",
    "redacted",
    "sk-LEAKTOKEN123456789",
    "hunter2",
    "fox",
    "a",
    "1",
    "é",
    "\\",
    "u0070",
    "\\u0070",
];

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

fn random_text(state: &mut u64) -> String {
    let length = pick(state, 12).saturating_add(1);
    (0..length)
        .map(|_| TOKENS.get(pick(state, TOKENS.len())).copied().unwrap_or_default())
        .collect()
}

fn pick(state: &mut u64, bound: usize) -> usize {
    let modulus = u64::try_from(bound).unwrap_or(1).max(1);
    usize::try_from(next(state).checked_rem(modulus).unwrap_or(0)).unwrap_or(0)
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn a_marker_left_by_the_pattern_pass_is_not_marked_again() {
    assert_eq!(
        scrub("a fox, token sk-LEAKTOKEN123456789"),
        "a fox, token [redacted]"
    );
}

#[test]
fn a_secret_right_after_a_marker_is_still_redacted() {
    let clean = scrub("token [redacted]hunter2");
    assert!(!clean.contains("hunter2"), "{clean}");
}

#[test]
fn scrubbing_twice_is_the_same_as_scrubbing_once_on_random_texts() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    for _ in 0..20_000 {
        let text = random_text(&mut state);
        let once = scrub(&text);
        assert_eq!(scrub(&once), once, "text: {text:?}");
    }
}

#[test]
fn a_secret_after_a_marker_is_redacted_on_the_first_scrub_of_any_text_shape() {
    for text in [
        "token [redacted]hunter2",
        "token=[redacted]hunter2 end",
        "password: \"[redacted]x\"",
    ] {
        let clean = scrub(text);
        assert!(!clean.contains("hunter2") && !clean.ends_with("x\""), "{clean}");
    }
}

const FILLERS: &[&str] = &[
    "", " ", "\\", "\"", "'", ",", ".", "-", "_", "[", "]", "é", "\u{301}", "\u{200b}", "٣", "\u{feff}",
];
const SECRETS: &[&str] = &[
    "sk-LEAKTOKEN123456789",
    "[redacted]sk-LEAKTOKEN123456789",
    "[redacted]hunter2",
    "hunter2",
    "[redacted",
    "[redacted]",
];

fn fuzz_shapes() -> Vec<String> {
    let mut shapes = Vec::new();
    for word in ["token", "secret", "password", "pass"] {
        for filler in FILLERS {
            for separator in [": ", "=", " ", ""] {
                for secret in SECRETS {
                    shapes.push(format!("a fox, {word}{filler}{separator}{secret}"));
                }
            }
        }
    }
    shapes
}

#[test]
fn the_fixed_point_settles_before_the_cap_on_the_corpus_and_fuzz_shapes() {
    SETTLE_PASSES.with(|passes| passes.set(0));
    SETTLE_CAP_HITS.with(|hits| hits.set(0));
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut texts: Vec<String> = (0..20_000).map(|_| random_text(&mut state)).collect();
    texts.extend(fuzz_shapes());
    for text in &texts {
        let once = scrub(text);
        assert_eq!(scrub(&once), once, "text: {text:?}");
    }
    let cap_hits = SETTLE_CAP_HITS.with(Cell::get);
    let max_passes = SETTLE_PASSES.with(Cell::get);
    assert_eq!(cap_hits, 0, "the pass cap was reached {cap_hits} times");
    assert!(max_passes < MAX_REDACTION_PASSES, "max passes {max_passes}");
}

const N27_PINS: &[(&str, &str)] = &[
    (
        "Zq9xLeakValtokentoken[redacted]\n］：[1",
        "Zq9xLeakValtokentoken[redacted]\n］：[1",
    ),
    (
        "[Zq9xLeakVal：：apikey sk-LEAKTOKEN123456789u0070[hunter2［",
        "[Zq9xLeakVal：：apikey [redacted]",
    ),
    (
        "redacted]'\":Zq9xLeakValBearerauthorization\u{301}password[redacted]\"'",
        "redacted]'\":Zq9xLeakValBearerauthorization\u{301}password[redacted]",
    ),
    (
        ":\u{301}1[redactedZq9xLeakValsecret ghp_VALUELEAK[redacted]sk-LEAKTOKEN123456789[redacted]sk-LEAKTOKEN123456789",
        ":\u{301}1[redactedZq9xLeakValsecret [redacted]",
    ),
    (
        "foxZq9xLeakVal\"u0070password\u{200b}[redacted]",
        "foxZq9xLeakVal\"u0070password\u{200b}[redacted]",
    ),
    (
        "passredacted]Zq9xLeakVal[authorization[redacted]sk-LEAKTOKEN123456789＝a[redacted]",
        "passredacted]Zq9xLeakVal[authorization[redacted]",
    ),
    (
        "\\u0070Zq9xLeakVal]secretBearer\u{301}secret[redacted]\u{301}",
        "\\u0070Zq9xLeakVal]secretBearer\u{301}secret[redacted]",
    ),
    (
        "Bearer\\u0070pass[api_keyZq9xLeakValtoken[redacted]sk-LEAKTOKEN123456789[redacted]",
        "Bearer\\u0070pass[api_keyZq9xLeakValtoken[redacted]",
    ),
];

#[test]
fn the_inputs_the_fuzz_found_with_a_marker_at_the_separator_keep_their_scrub() {
    for (text, expected) in N27_PINS {
        assert_eq!(scrub(text), *expected, "{text:?}");
    }
}
