//! The ASCII fast path of the keyed scan must give the same output as the full scan.
use super::keyed::{redact_keyed_values, scan_keyed_values};

const ASCII_PIECES: &[&str] = &[
    "token",
    "password",
    "api_key",
    "bearer",
    "authorization",
    "cookie",
    "://",
    "sk-",
    "AKIA",
    "eyJ",
    "_live",
    "pass",
    "pwd",
    "note",
    "a",
    "Z",
    "9",
    ":",
    "=",
    "-",
    " ",
    "\"",
    "'",
    "\n",
    "\t",
    "\\",
    ".",
    "@",
    "\u{1}",
];

const MIXED_PIECES: &[&str] = &[
    "\u{212a}",
    "\u{17f}",
    "\u{131}",
    "\u{2236}",
    "\u{a0}",
    "\u{e0001}",
    "\u{301}",
    "\u{fe0f}",
    "\u{1ce1}",
    "é",
    "\u{3000}",
    "\u{ff1a}",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0.wrapping_shl(13);
        self.0 ^= self.0.wrapping_shr(7);
        self.0 ^= self.0.wrapping_shl(17);
        usize::try_from(self.0.checked_rem(u64::try_from(bound).unwrap_or(1)).unwrap_or(0)).unwrap_or(0)
    }
}

fn random_text(rng: &mut Rng, mixed: bool) -> String {
    let pieces = ASCII_PIECES
        .len()
        .saturating_add(if mixed { MIXED_PIECES.len() } else { 0 });
    let mut text = String::new();
    for _ in 0..=rng.below(12) {
        let index = rng.below(pieces);
        let piece = match ASCII_PIECES.get(index) {
            Some(piece) => piece,
            None => MIXED_PIECES
                .get(index.saturating_sub(ASCII_PIECES.len()))
                .unwrap_or(&""),
        };
        text.push_str(piece);
    }
    text
}

#[test]
fn the_fast_path_matches_the_full_scan_on_random_ascii_and_mixed_input() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut redacted = 0_usize;
    for case in 0..60_000 {
        let text = random_text(&mut rng, case % 3 != 0);
        let fast = redact_keyed_values(&text);
        assert_eq!(fast, scan_keyed_values(&text), "{text:?}");
        redacted += usize::from(fast.is_some());
    }
    assert!(redacted > 1_000, "only {redacted} cases exercised a redaction");
}
