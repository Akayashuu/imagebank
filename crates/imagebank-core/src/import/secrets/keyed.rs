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

const LONG_VALUE: usize = 16;

pub(super) fn redact_keyed_values(text: &str) -> Option<String> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut settled = 0;
    for (separator, _) in text.match_indices([':', '=']) {
        if separator < settled || !names_a_secret(key_before(text, separator)) {
            continue;
        }
        if let Some((start, end)) = value_after(text, separator.saturating_add(1)) {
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

fn key_before(text: &str, separator: usize) -> &str {
    let head = text
        .get(..separator)
        .unwrap_or_default()
        .trim_end_matches(['"', '\'', ' ', '\t']);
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
        || matches!(character, '_' | '-' | '.' | ' ' | '\t')
}

fn is_ignorable(character: char) -> bool {
    matches!(
        u32::from(character),
        0x00AD | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF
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
    matches!(character, '_' | '-' | '.' | ' ' | '\t')
}

fn fold_name(name: &str) -> String {
    let stripped: String = name
        .nfkc()
        .filter(|character| !is_ignorable(*character) && !is_name_separator(*character))
        .collect();
    skeleton_of(&stripped)
}

fn value_after(text: &str, start: usize) -> Option<(usize, usize)> {
    let rest = text.get(start..)?;
    let value = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    let value_start = start.saturating_add(rest.len().saturating_sub(value.len()));
    let first = value.chars().next()?;
    if matches!(first, '"' | '\'') {
        return quoted_value(value, value_start, first);
    }
    let token_length = value
        .find(|character: char| character.is_whitespace() || matches!(character, ',' | ';' | '"' | '\''))
        .unwrap_or(value.len());
    let token = value.get(..token_length)?;
    if token.is_empty() {
        return None;
    }
    let glued = value_start == start;
    let token_ends_the_clause = match value.get(token_length..).unwrap_or_default().chars().next() {
        None => true,
        Some(character) => matches!(character, '\n' | '\r' | ',' | ';' | '"' | '\''),
    };
    let looks_like_a_secret =
        token.chars().any(|character| !character.is_ascii_lowercase()) || token.len() >= LONG_VALUE;
    (glued || token_ends_the_clause || looks_like_a_secret)
        .then_some((value_start, value_start.saturating_add(token.len())))
}

fn quoted_value(value: &str, value_start: usize, quote: char) -> Option<(usize, usize)> {
    let inside = value.get(quote.len_utf8()..)?;
    let closing = inside
        .char_indices()
        .find(|(_, character)| *character == quote || *character == '\n')
        .filter(|(_, character)| *character == quote)
        .map(|(index, _)| index)?;
    let end = value_start
        .saturating_add(quote.len_utf8())
        .saturating_add(closing)
        .saturating_add(quote.len_utf8());
    Some((value_start, end))
}
