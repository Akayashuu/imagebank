use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory, VariationSelector};
use icu_properties::{CodePointMapData, CodePointSetData};
use unicode_normalization::UnicodeNormalization;

use crate::confusables::skeleton_of;

const REDACTED: &str = "[redacted]";

const SECRET_WORDS: &[&str] = &[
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

const PASS_WORDS: &[&str] = &["pass", "pwd"];

pub(super) fn redact_keyed_values(text: &str) -> Option<String> {
    if text.is_ascii() && !text.chars().any(is_separator) {
        return None;
    }
    scan_keyed_values(text)
}

pub(super) fn scan_keyed_values(text: &str) -> Option<String> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut settled = 0;
    for (separator, character) in text.char_indices() {
        if separator < settled || !is_separator(character) || !names_a_secret(key_before(text, separator)) {
            continue;
        }
        if let Some((start, end)) = value_after(text, separator.saturating_add(character.len_utf8())) {
            settled = end;
            spans.push((start, end));
        }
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

fn is_separator(character: char) -> bool {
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

fn key_before(text: &str, separator: usize) -> &str {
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

fn is_key_character(character: char) -> bool {
    character.is_alphanumeric()
        || is_ignorable(character)
        || character.is_whitespace()
        || matches!(character, '_' | '-' | '.' | '\\')
}

fn is_ignorable(character: char) -> bool {
    if character.is_ascii() {
        return false;
    }
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(character)
        || CodePointSetData::new::<VariationSelector>().contains(character)
        || matches!(
            CodePointMapData::<GeneralCategory>::new().get(character),
            GeneralCategory::Format | GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
        )
}

fn names_a_secret(key: &str) -> bool {
    let joined = fold_name(key);
    if SECRET_WORDS.iter().any(|word| joined.ends_with(word)) {
        return true;
    }
    let last_word = key
        .rsplit(is_name_separator)
        .next()
        .map(fold_name)
        .unwrap_or_default();
    PASS_WORDS.contains(&joined.as_str()) || PASS_WORDS.contains(&last_word.as_str())
}

fn is_name_separator(character: char) -> bool {
    character.is_whitespace() || matches!(character, '_' | '-' | '.')
}

fn fold_name(name: &str) -> String {
    let stripped: String = decode_unicode_escapes(name)
        .nfkd()
        .filter(|character| !is_ignorable(*character) && !is_name_separator(*character))
        .collect();
    skeleton_of(&stripped)
}

fn decode_unicode_escapes(name: &str) -> String {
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
    decoded
}

fn hex_character(hex: &str) -> Option<char> {
    if hex.len() != 4 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

fn value_after(text: &str, start: usize) -> Option<(usize, usize)> {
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
