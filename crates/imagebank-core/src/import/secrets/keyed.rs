use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;

use super::keyed_fold::KeyScan;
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
];

pub(super) const PASS_WORDS: &[&str] = &["pass", "pwd"];

pub(super) fn redact_keyed_values(text: &str) -> Option<String> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut settled = 0;
    let mut scan = KeyScan::default();
    for (separator, character) in text.char_indices() {
        if separator >= settled
            && is_separator(character)
            && scan.names_a_secret()
            && let Some((start, end)) = value_after(text, value_start_after(text, separator, character))
        {
            settled = end;
            spans.push((start, end));
        }
        scan.advance(character);
    }
    if spans.is_empty() {
        return None;
    }
    let mut clean = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, end) in spans {
        clean.push_str(text.get(copied..start).unwrap_or_default());
        clean.push_str(REDACTED);
        copied = end;
    }
    clean.push_str(text.get(copied..).unwrap_or_default());
    Some(clean)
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
    if character.is_whitespace() || is_ignorable(character) {
        return false;
    }
    if CodePointMapData::<GeneralCategory>::new().get(character) == GeneralCategory::SpacingMark {
        return true;
    }
    !character.is_alphanumeric()
        || !character.nfkd().any(char::is_alphanumeric)
        || is_colon_or_equals_look_alike(character)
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
        || matches!(character, '_' | '-' | '.' | '\\' | '$' | '@')
}

pub(super) fn is_ignorable(character: char) -> bool {
    if character.is_ascii() {
        return false;
    }
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(character)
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

pub(super) fn value_after(text: &str, start: usize) -> Option<(usize, usize)> {
    let rest = text.get(start..)?;
    let value = rest.trim_start_matches(char::is_whitespace);
    let value_start = start.saturating_add(rest.len().saturating_sub(value.len()));
    let first = value.chars().next()?;
    if matches!(first, '"' | '\'') {
        return Some(quoted_value(value, value_start, first));
    }
    let line_length = value.find(['\n', '\r']).unwrap_or(value.len());
    Some((value_start, value_start.saturating_add(line_length)))
}

fn quoted_value(value: &str, value_start: usize, quote: char) -> (usize, usize) {
    let quote_length = quote.len_utf8();
    let inside = value.get(quote_length..).unwrap_or_default();
    let end = closing_quote_end(inside, quote);
    (
        value_start,
        value_start.saturating_add(quote_length).saturating_add(end),
    )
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
