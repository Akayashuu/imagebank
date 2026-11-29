use std::mem;

use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::keyed::{
    LineBreaks, PASS_WORDS, SECRET_WORDS, cover, hex_character, is_ignorable, is_key_character,
    is_name_separator, is_separator, keyed_spans, value_after,
};
use super::keyed_fold::decimal_value;
use crate::confusables::skeleton_of;

const TOKENS: &[&str] = &[
    "pass", "passw", "rd", "word", "pwd", "secret", "token", "password", "_", "-", ".", " ", "\"", "'", ":",
    "=", "\\u0070", "\\u00", "\\", "u", "\\u", "\u{200b}", "\u{301}", "\u{665}", "\u{130}", "ß", "ｐ", "a",
    "1", "\n", ",", "\u{ff9e}", "\\u200b", "\\u0301", "\\uD800", "\\u0020", "é", "$", "@", "\\u0024",
    "\\u0040", "\\u005f", "\u{ff04}", "\u{ff20}", "\u{ff3f}", "\u{fe6b}", "\u{ff0e}", "\\uff04", "\\uff20",
];

const REFERENCE_UNSPACED_PUNCTUATION: [char; 22] = [
    '\u{2014}', '\u{2015}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}', '\u{3001}', '\u{3002}', '\u{3009}',
    '\u{300b}', '\u{300d}', '\u{300f}', '\u{3011}', '\u{ff01}', '\u{ff09}', '\u{ff0c}', '\u{ff0e}',
    '\u{ff1f}', '\u{ff3d}', '\u{ff5d}', '\u{ff61}', '\u{ff63}', '\u{ff64}',
];

const REFERENCE_DASHES: [char; 22] = [
    '\u{02d7}',
    '\u{05be}',
    '\u{06d4}',
    '\u{1806}',
    '\u{1bf3}',
    '\u{2010}',
    '\u{2011}',
    '\u{2012}',
    '\u{2013}',
    '\u{2014}',
    '\u{2015}',
    '\u{2043}',
    '\u{2212}',
    '\u{2796}',
    '\u{2e17}',
    '\u{2e3a}',
    '\u{2e3b}',
    '\u{301c}',
    '\u{30fc}',
    '\u{fe31}',
    '\u{fe58}',
    '\u{10191}',
];

const REFERENCE_DOTS: [char; 11] = [
    '\u{00b7}',
    '\u{0589}',
    '\u{0701}',
    '\u{0702}',
    '\u{2027}',
    '\u{3002}',
    '\u{a60e}',
    '\u{abec}',
    '\u{ff61}',
    '\u{10a50}',
    '\u{1d16d}',
];

const REFERENCE_UNDERSCORES: [char; 2] = ['\u{02cd}', '\u{2017}'];

fn reference_look_alike(character: char) -> char {
    if REFERENCE_DASHES.contains(&character) {
        '-'
    } else if REFERENCE_DOTS.contains(&character) {
        '.'
    } else if REFERENCE_UNDERSCORES.contains(&character) {
        '_'
    } else {
        character
    }
}

fn reference_key_symbol(character: char) -> char {
    if character.is_ascii() {
        return character;
    }
    let look_alike = reference_look_alike(character);
    if look_alike != character {
        return look_alike;
    }
    let pieces: Vec<char> = character
        .nfkd()
        .filter(|piece| !is_ignorable(*piece))
        .map(reference_look_alike)
        .collect();
    match pieces.as_slice() {
        [symbol @ ('_' | '-' | '.' | '$' | '@')] => *symbol,
        _ => character,
    }
}

fn reference_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for (separator, character) in text.char_indices() {
        if !is_separator(character)
            || !reference_names_a_secret(reference_key_before(text, separator))
            || reference_ends_a_sentence(text, separator, character)
        {
            continue;
        }
        let value_start = separator.saturating_add(character.len_utf8());
        if let Some(span) = value_after(text, value_start, &mut LineBreaks::default()) {
            cover(&mut spans, span);
        }
    }
    spans
}

fn reference_ends_a_sentence(text: &str, separator: usize, character: char) -> bool {
    let before = text.get(..separator).unwrap_or_default();
    let after = text
        .get(separator.saturating_add(character.len_utf8())..)
        .unwrap_or_default();
    let quoted = before.trim_end().ends_with(['"', '\'']);
    let is_stop = |next: char| {
        let pieces: Vec<char> = next.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
        reference_key_symbol(next) == '.'
            || matches!(
                pieces.as_slice(),
                [',' | '.' | '!' | '?' | ')' | ']' | '}' | '"' | '\'']
            )
    };
    let colon_like = |next: char| matches!(skeleton_of(&next.to_string()).as_str(), ":" | "=");
    let closes_a_word =
        |next: char| !colon_like(next) && (is_stop(next) || REFERENCE_UNSPACED_PUNCTUATION.contains(&next));
    let reads_as_prose = |rest: &str| {
        let value = rest.trim_start();
        let line = value.split(['\n', '\r']).next().unwrap_or_default();
        reference_prose_words(line).iter().all(|word| {
            let core = word.trim_end_matches(closes_a_word);
            let closing = word.chars().count().saturating_sub(core.chars().count());
            let mut letters = core.chars();
            letters.next().is_some_and(char::is_alphabetic)
                && letters.all(|letter| letter.is_alphabetic() && !letter.is_uppercase())
                && core.chars().count() <= 64
                && closing <= 8
        })
    };
    let blank_then_prose =
        |rest: &str| rest.chars().next().is_none_or(char::is_whitespace) && reads_as_prose(rest);
    if quoted || colon_like(character) {
        return false;
    }
    if REFERENCE_UNSPACED_PUNCTUATION.contains(&character) {
        return reference_follows_a_bare_word(before) && reads_as_prose(after);
    }
    if reference_key_symbol(character) == '-' {
        let before_run = before.trim_end_matches(|previous| reference_key_symbol(previous) == '-');
        return before_run.ends_with(char::is_whitespace)
            && reference_follows_a_bare_word(before_run)
            && blank_then_prose(after.trim_start_matches(|next| reference_key_symbol(next) == '-'));
    }
    is_stop(character)
        && reference_follows_a_bare_word(before.trim_end_matches(is_stop))
        && blank_then_prose(after.trim_start_matches(is_stop))
}

fn reference_prose_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    for piece in line.split_whitespace() {
        let mut word = String::new();
        for character in piece.chars() {
            let after_unspaced = word
                .chars()
                .next_back()
                .is_some_and(|before| REFERENCE_UNSPACED_PUNCTUATION.contains(&before));
            if after_unspaced && character.is_alphabetic() {
                words.push(mem::take(&mut word));
            }
            word.push(character);
        }
        words.push(word);
    }
    words
}

fn reference_follows_a_bare_word(before: &str) -> bool {
    let head = before.trim_end();
    let word = head.trim_end_matches(|character: char| character.is_ascii_lowercase());
    let opener = word.chars().next_back();
    let word = head.get(word.len()..).unwrap_or_default();
    [
        "pass",
        "password",
        "passphrase",
        "secret",
        "token",
        "credential",
        "credentials",
        "authorization",
    ]
    .contains(&word)
        && opener.is_none_or(|character| {
            character.is_whitespace()
                || matches!(character, '"' | '\'' | '`' | '(' | '[' | '{')
                || matches!(
                    CodePointMapData::<GeneralCategory>::new().get(character),
                    GeneralCategory::OpenPunctuation
                        | GeneralCategory::InitialPunctuation
                        | GeneralCategory::OtherLetter
                )
        })
}

fn reference_key_before(text: &str, separator: usize) -> &str {
    let head = text
        .get(..separator)
        .unwrap_or_default()
        .trim_end_matches(|character: char| matches!(character, '"' | '\'') || character.is_whitespace());
    let key_start = head
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_key_character(*character))
        .last()
        .map_or(head.len(), |(index, _)| index);
    head.get(key_start..).unwrap_or_default()
}

fn reference_names_a_secret(key: &str) -> bool {
    let decoded = reference_decode(key);
    let after_last_symbol = decoded.rsplit(['$', '@']).next().unwrap_or_default();
    reference_reads_a_secret(&decoded)
        || reference_reads_a_secret(after_last_symbol)
        || reference_symbol_run_ends(&decoded)
            .filter_map(|end| decoded.get(end..))
            .any(|rest| PASS_WORDS.contains(&reference_fold_name(rest).as_str()))
}

fn reference_symbol_run_ends(decoded: &str) -> impl Iterator<Item = usize> + '_ {
    let is_symbol = |character: char| matches!(character, '$' | '@');
    decoded
        .char_indices()
        .zip(decoded.chars().skip(1))
        .filter(move |((_, character), next)| is_symbol(*character) && !is_symbol(*next))
        .map(|((index, character), _)| index.saturating_add(character.len_utf8()))
}

fn reference_reads_a_secret(decoded: &str) -> bool {
    let joined = reference_fold_name(decoded);
    if SECRET_WORDS.iter().any(|word| joined.ends_with(word)) {
        return true;
    }
    let last_word = decoded
        .trim_end_matches(is_name_separator)
        .rsplit(is_name_separator)
        .next()
        .map(reference_fold_name)
        .unwrap_or_default();
    PASS_WORDS.contains(&joined.as_str()) || PASS_WORDS.contains(&last_word.as_str())
}

fn reference_fold_name(decoded: &str) -> String {
    let stripped: String = decoded
        .nfkd()
        .filter(|character| !is_ignorable(*character) && !is_name_separator(*character))
        .collect();
    skeleton_of(&stripped)
}

fn reference_decode(name: &str) -> String {
    let mut decoded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(index) = rest.find("\\u") {
        decoded.push_str(rest.get(..index).unwrap_or_default());
        let after = rest.get(index.saturating_add(2)..).unwrap_or_default();
        if let Some(character) = hex_character(after.get(..4).unwrap_or_default()) {
            decoded.push(character);
            rest = after.get(4..).unwrap_or_default();
        } else {
            decoded.push_str("\\u");
            rest = after;
        }
    }
    decoded.push_str(rest);
    decoded.chars().map(reference_key_symbol).collect()
}

fn covers(outer: &[(usize, usize)], inner: &[(usize, usize)]) -> bool {
    inner.iter().all(|(start, end)| {
        outer
            .iter()
            .any(|(outer_start, outer_end)| outer_start <= start && end <= outer_end)
    })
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
fn the_scanner_redacts_every_span_the_reference_redacts_on_random_short_texts() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..200_000 {
        let text = random_text(&mut state);
        let reference = reference_spans(&text);
        assert!(covers(&keyed_spans(&text), &reference), "text: {text:?}");
    }
}

#[test]
fn every_decimal_digit_has_the_value_of_its_ascii_form_and_counts_up_in_blocks_of_ten() {
    let categories = CodePointMapData::<GeneralCategory>::new();
    let digits: Vec<char> = (0..=0x0010_FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|character| categories.get(*character) == GeneralCategory::DecimalNumber)
        .collect();
    assert!(digits.len() >= 600);
    for pair in digits.windows(2) {
        if let [before, after] = pair
            && u32::from(*after) == u32::from(*before) + 1
        {
            assert_eq!(
                decimal_value(*after),
                decimal_value(*before).map(|value| (value + 1) % 10),
                "U+{:04X} after U+{:04X}",
                u32::from(*after),
                u32::from(*before)
            );
        }
    }
    for digit in digits {
        let compatibility: Vec<char> = digit.nfkd().collect();
        if let [only] = compatibility.as_slice()
            && let Some(value) = only.to_digit(10)
        {
            assert_eq!(decimal_value(digit), Some(value), "U+{:04X}", u32::from(digit));
        }
    }
}
