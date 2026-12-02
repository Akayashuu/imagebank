use std::cell::RefCell;
use std::rc::Rc;

use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script, UnicodeScript};

use super::character_memo::CharacterMemo;
use super::keyed_fold::KeyScan;
use super::keyed_fold::pieces::unmarked_skeleton;
use super::wrapped_value::WrappedValue;
use crate::confusables::skeleton_of;

pub(super) const REDACTED: &str = "[redacted]";

pub(super) const SECRET_WORDS: &[&str] = &[
    "secret",
    "token",
    "password",
    "passwd",
    "passphrase",
    "authorization",
    "credential",
    "credentials",
    "apikey",
    "privatekey",
    "accesskey",
    "accountkey",
    "secretkey",
];

pub(super) const PASS_WORDS: &[&str] = &["pass", "pwd"];

const ITERATION_MARKS: [char; 12] = [
    '\u{3005}', '\u{3031}', '\u{3032}', '\u{3033}', '\u{3034}', '\u{3035}', '\u{303b}', '\u{309d}',
    '\u{309e}', '\u{30fd}', '\u{30fe}', '\u{a015}',
];

pub(super) fn is_unspaced_letter(character: char) -> bool {
    if character.is_ascii() {
        return false;
    }
    let category = CodePointMapData::<GeneralCategory>::new().get(character);
    ITERATION_MARKS.contains(&character)
        || category == GeneralCategory::OtherLetter
        || (category == GeneralCategory::ModifierLetter
            && character
                .script_extension()
                .iter()
                .any(is_written_without_spacing))
}

fn is_written_without_spacing(script: Script) -> bool {
    !matches!(
        script,
        Script::Latin | Script::Greek | Script::Cyrillic | Script::Common | Script::Inherited
    )
}

pub(super) const ORDINARY_PASS_WORDS: &[&str] = &[
    "bandpass",
    "bypass",
    "compass",
    "encompass",
    "gyrocompass",
    "highpass",
    "impass",
    "lowpass",
    "multipass",
    "overpass",
    "surpass",
    "trespass",
    "underpass",
];

const ARABIC_TATWEEL: char = '\u{0640}';

thread_local! {
    static SEPARATORS: RefCell<CharacterMemo<bool>> = RefCell::new(CharacterMemo::new());
    static KEY_SYMBOLS: RefCell<CharacterMemo<char>> = RefCell::new(CharacterMemo::new());
    static LETTER_SYMBOLS: RefCell<CharacterMemo<bool>> = RefCell::new(CharacterMemo::new());
    static SEPARATING_PIECES: RefCell<CharacterMemo<Option<Rc<[char]>>>> = RefCell::new(CharacterMemo::new());
}

pub(super) fn redact_keyed_values(text: &str) -> Option<String> {
    redact_spans(text, &keyed_spans(text))
}

pub(super) fn keyed_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut breaks = LineBreaks::default();
    let mut scan = KeyScan::default();
    for (offset, character) in text.char_indices() {
        let value_start = value_start_after(text, offset, character);
        let mut scan_unit = |unit: char| {
            if is_separator(unit)
                && scan.names_a_secret()
                && let Some(span) = value_after(text, value_start, &mut breaks)
            {
                cover(&mut spans, span);
            }
            scan.advance(unit);
        };
        match separating_pieces(character) {
            Some(pieces) => pieces.iter().copied().for_each(scan_unit),
            None => scan_unit(character),
        }
    }
    spans
}

fn separating_pieces(character: char) -> Option<Rc<[char]>> {
    if character.is_ascii() {
        return None;
    }
    SEPARATING_PIECES.with_borrow_mut(|memo| memo.reading(character, pieces_holding_a_separator))
}

fn pieces_holding_a_separator(character: char) -> Option<Rc<[char]>> {
    if is_separator(character) {
        return None;
    }
    let pieces: Vec<char> = character.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
    (pieces.len() > 1 && pieces.iter().any(|piece| is_separator(*piece))).then(|| pieces.into())
}

pub(super) fn cover(spans: &mut Vec<(usize, usize)>, (start, end): (usize, usize)) {
    match spans.last_mut() {
        Some(last) if start < last.1 => last.1 = last.1.max(end),
        _ => spans.push((start, end)),
    }
}

pub(super) fn redact_spans(text: &str, spans: &[(usize, usize)]) -> Option<String> {
    if spans.is_empty() {
        return None;
    }
    let mut clean = String::with_capacity(text.len());
    let mut copied = 0;
    for &(start, end) in spans {
        clean.push_str(text.get(copied..start).unwrap_or_default());
        clean.push_str(REDACTED);
        copied = end;
    }
    clean.push_str(text.get(copied..).unwrap_or_default());
    Some(clean)
}

#[derive(Default)]
pub(super) struct LineBreaks {
    searched_from: usize,
    next: usize,
    wrapped: WrappedValue,
}

impl LineBreaks {
    fn next_at_or_after(&mut self, text: &str, position: usize) -> usize {
        if !(self.searched_from..=self.next).contains(&position) {
            let rest = text.get(position..).unwrap_or_default();
            self.searched_from = position;
            self.next = position.saturating_add(rest.find(['\n', '\r']).unwrap_or(rest.len()));
        }
        self.next
    }
}

fn value_start_after(text: &str, separator: usize, character: char) -> usize {
    if text
        .get(separator..)
        .is_some_and(|rest| rest.starts_with(REDACTED))
    {
        separator
    } else {
        separator.saturating_add(character.len_utf8())
    }
}

pub(super) fn is_separator(character: char) -> bool {
    if character.is_ascii() {
        return !character.is_alphanumeric() && !character.is_whitespace();
    }
    SEPARATORS.with_borrow_mut(|memo| memo.reading(character, is_non_ascii_separator))
}

fn is_non_ascii_separator(character: char) -> bool {
    if character.is_whitespace() || is_ignorable(character) {
        return false;
    }
    let category = CodePointMapData::<GeneralCategory>::new().get(character);
    if category == GeneralCategory::SpacingMark {
        return true;
    }
    !character.is_alphanumeric()
        || !character.nfkd().any(char::is_alphanumeric)
        || is_colon_or_equals_look_alike(character)
        || (category == GeneralCategory::ModifierLetter && looks_like_no_letter(character))
}

fn is_letter_symbol(character: char) -> bool {
    LETTER_SYMBOLS.with_borrow_mut(|memo| memo.reading(character, reads_as_letters))
}

fn reads_as_letters(character: char) -> bool {
    let decomposed: String = character.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
    !decomposed.is_empty()
        && (decomposed.chars().all(char::is_alphanumeric)
            || unmarked_skeleton(&decomposed).chars().all(char::is_alphanumeric))
}

fn looks_like_no_letter(character: char) -> bool {
    let decomposed: String = character.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
    !skeleton_of(&decomposed).chars().any(char::is_alphanumeric)
}

fn is_colon_or_equals_look_alike(character: char) -> bool {
    let mut buffer = [0; 4];
    matches!(
        skeleton_of(character.encode_utf8(&mut buffer)).as_str(),
        ":" | "="
    )
}

pub(super) fn is_key_character(character: char) -> bool {
    character.is_alphanumeric()
        || is_ignorable(character)
        || character.is_whitespace()
        || matches!(as_key_symbol(character), '_' | '-' | '.' | '\\' | '$' | '@')
        || (!character.is_ascii() && is_letter_symbol(character))
}

pub(super) fn as_key_symbol(character: char) -> char {
    if character.is_ascii() {
        return character;
    }
    KEY_SYMBOLS.with_borrow_mut(|memo| memo.reading(character, non_ascii_key_symbol))
}

fn non_ascii_key_symbol(character: char) -> char {
    let look_alike = look_alike_symbol(character);
    if look_alike != character {
        return look_alike;
    }
    let mut pieces = character
        .nfkd()
        .filter(|piece| !is_ignorable(*piece))
        .map(look_alike_symbol);
    match (pieces.next(), pieces.next()) {
        (Some(symbol @ ('_' | '-' | '.' | '$' | '@')), None) => symbol,
        _ => character,
    }
}

const LOOK_ALIKE_SYMBOLS: [(char, char); 35] = [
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
    ('\u{02d7}', '-'),
    ('\u{06d4}', '-'),
    ('\u{1bf3}', '-'),
    ('\u{2010}', '-'),
    ('\u{2011}', '-'),
    ('\u{2012}', '-'),
    ('\u{2013}', '-'),
    ('\u{2043}', '-'),
    ('\u{2212}', '-'),
    ('\u{2796}', '-'),
    ('\u{fe58}', '-'),
    ('\u{10191}', '-'),
    ('\u{0701}', '.'),
    ('\u{0702}', '.'),
    ('\u{3002}', '.'),
    ('\u{a60e}', '.'),
    ('\u{abec}', '.'),
    ('\u{ff61}', '.'),
    ('\u{10a50}', '.'),
    ('\u{1d16d}', '.'),
];

pub(super) fn look_alike_symbol(character: char) -> char {
    LOOK_ALIKE_SYMBOLS
        .iter()
        .find(|(look_alike, _)| *look_alike == character)
        .map_or(character, |(_, symbol)| *symbol)
}

pub(super) fn is_ignorable(character: char) -> bool {
    if character.is_ascii() {
        return false;
    }
    character == ARABIC_TATWEEL
        || CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(character)
        || matches!(
            CodePointMapData::<GeneralCategory>::new().get(character),
            GeneralCategory::Format | GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
        )
}

pub(super) fn is_name_separator(character: char) -> bool {
    character.is_whitespace() || matches!(character, '_' | '-' | '.')
}

pub(super) fn hex_character(hex: &str) -> Option<char> {
    if hex.len() != 4 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

pub(super) fn value_after(text: &str, start: usize, breaks: &mut LineBreaks) -> Option<(usize, usize)> {
    let rest = text.get(start..)?;
    let value = rest.trim_start_matches(char::is_whitespace);
    let value_start = start.saturating_add(rest.len().saturating_sub(value.len()));
    let first = value.chars().next()?;
    if matches!(first, '"' | '\'') {
        let value_end = quoted_value_end(value, value_start, first);
        return Some((value_start, breaks.next_at_or_after(text, value_end)));
    }
    let line_end = breaks.next_at_or_after(text, value_start);
    Some((
        value_start,
        breaks.wrapped.end_of_keyed(text, value_start, line_end),
    ))
}

fn quoted_value_end(value: &str, value_start: usize, quote: char) -> usize {
    let quote_length = quote.len_utf8();
    let inside = value.get(quote_length..).unwrap_or_default();
    value_start
        .saturating_add(quote_length)
        .saturating_add(closing_quote_end(inside, quote))
}

fn closing_quote_end(inside: &str, quote: char) -> usize {
    let mut escaped = false;
    for (index, character) in inside.char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            return index.saturating_add(quote.len_utf8());
        }
    }
    inside.len()
}
