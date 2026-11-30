use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use super::{Redaction, scrub_text};
use crate::confusables::SKELETON_CALLS;

const MARKER: &str = "Zq7LeakMark";
const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

fn scrub_duration(text: &str) -> Duration {
    let start = Instant::now();
    let mut findings = Redaction::default();
    black_box(scrub_text(black_box(text), &mut findings));
    start.elapsed()
}

fn fastest_scrub_duration(text: &str) -> Duration {
    (0..TIMED_RUNS)
        .map(|_| scrub_duration(text))
        .min()
        .unwrap_or_default()
}

fn fastest_scrub_durations_in_turn(first: &str, second: &str) -> (Duration, Duration) {
    (0..TIMED_RUNS)
        .map(|_| (scrub_duration(first), scrub_duration(second)))
        .fold(
            (Duration::MAX, Duration::MAX),
            |(first_best, second_best), (first, second)| (first_best.min(first), second_best.min(second)),
        )
}

fn hostile(unit: &str, bytes: usize) -> String {
    unit.repeat(bytes.checked_div(unit.len()).unwrap_or(0))
}

const FORKING_COST_RATIO: u32 = 10;

const PROSE_COST_RATIO: u32 = 15;

const DOUBLED_COST_RATIO: u32 = 3;

const TIMED_RUNS: usize = 3;

const PROSE: &str = "a red fox jumps over the lazy dog, ";

const FORKING_UNITS: [&str; 12] = [
    "1 ", "1\"", "a1_", "a$_", "a@_", "a1", "@p@s$_", "$p", "\\u0024p", "$pass ", "AB", "ABc",
];

const REWRITTEN_SHAPE_UNITS: [&str; 14] = [
    "https://u:p@h ",
    "https://h:1/a@",
    "https://u@",
    "npm_Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc7F ",
    "MTA5NzQ2NzM2NjU0NzgwODI2Nw.GhLm7q.Zq7LeakMark9RtYv9BnKx3HdQw4Ez5S ",
    "x?sig=ab&",
    "u:p@h.io ",
    "u:p@",
    "gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd ",
    "g\u{200b}hp_Zq7LeakMark9RtYv9BnKx3Hd ",
    "\u{43a}\u{43e}\u{448}\u{43a}\u{430}-",
    "\u{200b}",
    "\u{ff47}\u{ff48}\u{ff50}_",
    "\u{43a}\u{143a}-",
];

fn hostile_shapes(bytes: usize) -> impl Iterator<Item = (&'static str, String)> {
    [
        ("a_", hostile("a_", bytes)),
        ("a.", hostile("a.", bytes)),
        ("a-", hostile("a-", bytes)),
        ("_", hostile("_", bytes)),
        (".", hostile(".", bytes)),
        ("-", hostile("-", bytes)),
        (
            "long key then separators",
            format!("{}{}", "x".repeat(8 * KIB), "_".repeat(bytes)),
        ),
        (
            "a full stop run after a pass word",
            format!("pass{} x", ".".repeat(bytes)),
        ),
        (
            "a spaced dash run after a pass word",
            format!("pass {} x", "-".repeat(bytes)),
        ),
        ("spaced dashes after pass words", hostile("pass - ", bytes)),
        (
            "words after a comma after pass words",
            hostile("pass, snowy peaks ", bytes),
        ),
        (
            "words after an ideographic comma after pass words",
            hostile("pass\u{3001}snowy", bytes),
        ),
        (
            "one comma line after pass words ending in a digit",
            format!("{} x9", hostile("pass, a ", bytes)),
        ),
        ("assignments chained in one value", hostile("password=", bytes)),
        (
            "wrapped lines after a keyed value",
            format!("token: {}", hostile("0123456789abcdef+/\n", bytes)),
        ),
        (
            "wrapped lines after keyed values",
            hostile("token=0123456789abcdef+/\n", bytes),
        ),
        (
            "wrapped lines after a signature",
            format!("x?sig={}", hostile("0123456789abcdef+/\n", bytes)),
        ),
        (
            "keys inside one value",
            format!("pass:{}", hostile("token:x ", bytes)),
        ),
        (
            "quoted keys inside one value",
            format!("pass:{}", hostile("token:'x\\' secret:\"y ", bytes)),
        ),
    ]
    .into_iter()
    .chain(FORKING_UNITS.map(|unit| (unit, hostile(unit, bytes))))
    .chain(REWRITTEN_SHAPE_UNITS.map(|unit| (unit, hostile(unit, bytes))))
    .chain(PRIVATE_KEY_UNITS.map(|unit| (unit, hostile(unit, bytes))))
}

#[test]
#[ignore = "release budget: run with --release --include-ignored"]
fn hostile_shapes_scale_linearly() {
    for ((name, small), (_, doubled)) in hostile_shapes(MIB).zip(hostile_shapes(2 * MIB)) {
        let (first, second) = fastest_scrub_durations_in_turn(&small, &doubled);
        assert!(
            second <= first * DOUBLED_COST_RATIO,
            "{name}: 1 MiB {first:?}, 2 MiB {second:?}"
        );
    }
}

const SIGNATURE_CHAIN_BYTES: usize = 512 * KIB;

const SIGNATURE_CHAIN_UNITS: [&str; 4] = [
    "&sig=0123456789abcdef+/\n",
    ";sig=0123456789abcdef+/\n",
    "token=0123456789abcdef+/\n&sig=0123456789abcdef+/\n",
    "&sig=0123456789abcdef+/\n0123456789abcdef+/\n",
];

#[test]
#[ignore = "release budget: run with --release --include-ignored"]
fn a_chain_of_signature_lines_scales_linearly() {
    for unit in SIGNATURE_CHAIN_UNITS {
        let small = format!("x?{}", hostile(unit, SIGNATURE_CHAIN_BYTES));
        let doubled = format!("x?{}", hostile(unit, 2 * SIGNATURE_CHAIN_BYTES));
        let first = fastest_scrub_duration(&small);
        let second = fastest_scrub_duration(&doubled);
        assert!(
            second <= first * DOUBLED_COST_RATIO,
            "{unit:?}: {first:?}, then {second:?} on twice the lines"
        );
    }
}

#[test]
#[ignore = "release budget: run with --release --include-ignored"]
fn sixteen_mib_of_each_shape_costs_at_most_a_few_prose_texts() {
    let prose = scrub_duration(&hostile(PROSE, 16 * MIB));
    let slow: Vec<(&str, Duration)> = [
        ("a_", hostile("a_", 16 * MIB)),
        ("a.", hostile("a.", 16 * MIB)),
        ("a-", hostile("a-", 16 * MIB)),
        (
            "long key then separators",
            format!("{}{}", "x".repeat(8 * KIB), "_".repeat(16 * MIB)),
        ),
        (
            "keys inside one value",
            format!("pass:{}", hostile("token:x ", 16 * MIB)),
        ),
        (
            "quoted keys inside one value",
            format!("pass:{}", hostile("token:'x\\' secret:\"y ", 16 * MIB)),
        ),
    ]
    .into_iter()
    .chain(FORKING_UNITS.map(|unit| (unit, hostile(unit, 16 * MIB))))
    .chain(REWRITTEN_SHAPE_UNITS.map(|unit| (unit, hostile(unit, 16 * MIB))))
    .map(|(name, text)| (name, scrub_duration(&text)))
    .filter(|(_, elapsed)| *elapsed > prose * PROSE_COST_RATIO)
    .collect();
    assert!(
        slow.is_empty(),
        "16 MiB of prose took {prose:?}, these shapes took more than {PROSE_COST_RATIO} times that: {slow:?}"
    );
}

#[test]
#[ignore = "release budget: run with --release --include-ignored"]
fn sixteen_mib_of_each_forking_shape_costs_at_most_a_few_separated_keys() {
    let separated = scrub_duration(&hostile("a_", 16 * MIB));
    let slow: Vec<(&str, Duration)> = FORKING_UNITS
        .into_iter()
        .map(|unit| (unit, scrub_duration(&hostile(unit, 16 * MIB))))
        .filter(|(_, elapsed)| *elapsed > separated * FORKING_COST_RATIO)
        .collect();
    assert!(
        slow.is_empty(),
        "16 MiB of a_ took {separated:?}, these forking shapes took more than {FORKING_COST_RATIO} times that: {slow:?}"
    );
}

const PRIVATE_KEY_UNITS: [&str; 12] = [
    "-----BEGIN PRIVATE KEY-----\n",
    "BEGIN PRIVATE KEY\n",
    "BEGIN RSA PRIVATE KEY\nProc-Type: 4\n",
    "BEGIN PRIVATE KEY\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAo\\nEND PRIVATE KEY ",
    "PuTTY-User-Key-File-3:",
    "-----BEGIN PRIVATE KEY-----x-----END PRIVATE KEY-----",
    "-----BEGIN ",
    "--BEGIN PRIVATE ",
    "-- begin \t",
    "-----END RSA PRIVATE KEY-----\n",
    "-",
    "-----BEGIN PRIVATE KEY\\nQk0=\\n-----END ",
];

#[test]
#[ignore = "release budget: run with --release --include-ignored"]
fn sixteen_mib_of_each_private_key_shape_costs_at_most_a_few_separated_keys() {
    let separated = scrub_duration(&hostile("a_", 16 * MIB));
    let slow: Vec<(&str, Duration)> = PRIVATE_KEY_UNITS
        .into_iter()
        .map(|unit| (unit, scrub_duration(&hostile(unit, 16 * MIB))))
        .filter(|(_, elapsed)| *elapsed > separated * FORKING_COST_RATIO)
        .collect();
    assert!(
        slow.is_empty(),
        "16 MiB of a_ took {separated:?}, these private key shapes took more than {FORKING_COST_RATIO} times that: {slow:?}"
    );
}

#[test]
fn a_secret_word_after_a_key_longer_than_any_window_is_redacted() {
    let text = format!("{}password: {MARKER}", "x".repeat(600));
    let mut findings = Redaction::default();
    assert!(!scrub_text(&text, &mut findings).contains(MARKER));
}

#[test]
fn a_secret_word_after_many_ignorables_inside_its_key_is_redacted() {
    let filler = "\u{200b}".repeat(300);
    let text = format!("pa{filler}ss{filler}word: {MARKER}");
    let mut findings = Redaction::default();
    assert!(!scrub_text(&text, &mut findings).contains(MARKER));
}

#[test]
fn each_long_secret_word_after_a_key_longer_than_any_window_is_redacted() {
    let leaking: Vec<&str> = ["credentials", "authorization", "privatekey", "passphrase"]
        .into_iter()
        .filter(|word| {
            let text = format!("{}{word}: {MARKER}", "x".repeat(600));
            let mut findings = Redaction::default();
            scrub_text(&text, &mut findings).contains(MARKER)
        })
        .collect();
    assert!(leaking.is_empty(), "leaked after a 600-char key: {leaking:?}");
}

#[test]
fn each_distinct_character_of_a_long_key_is_folded_once() {
    let text = "\u{43a}\u{43e}\u{448}\u{43a}\u{430}-".repeat(20_000);
    let characters = text.chars().count();
    SKELETON_CALLS.with(|calls| calls.set(0));
    scrub_text(&text, &mut Redaction::default());
    let calls = SKELETON_CALLS.with(Cell::get);
    assert!(calls > 0, "no skeleton counted");
    assert!(
        calls.saturating_mul(100) <= characters,
        "{calls} skeletons for {characters} characters"
    );
}
