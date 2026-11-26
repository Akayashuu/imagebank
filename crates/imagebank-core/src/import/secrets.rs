use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

const REDACTED: &str = "[redacted]";

const EXACT_NAMES: &[&str] = &[
    "secret",
    "token",
    "password",
    "passwd",
    "apikey",
    "privatekey",
    "accesskey",
    "secretkey",
    "clientsecret",
    "accesstoken",
    "refreshtoken",
    "authtoken",
    "bearertoken",
    "idtoken",
    "sessiontoken",
    "apitoken",
    "authorization",
    "cookie",
];

const ALWAYS_STEMS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "credential",
    "apikey",
    "privatekey",
    "signingkey",
    "accesskey",
    "cookie",
];

const TEXT_STEMS: &[&str] = &["token", "session"];

const HARMLESS_KEYS: &[&str] = &[
    "tokens",
    "maxtokens",
    "tokensused",
    "tokenscount",
    "prompttoken",
    "prompttokens",
    "stoptoken",
    "cachetoken",
    "samplingtoken",
];

const CREDENTIAL_SHAPES: &[(&str, &str)] = &[
    (
        r"(?i)(authorization\s*:\s*bearer)\s+[A-Za-z0-9._~+/=-]{6,}",
        "$1 [redacted]",
    ),
    (r"(?i)^(bearer[ \t]+)[A-Za-z0-9._~+/=-]{16,}$", "$1[redacted]"),
    (
        r"(?i)(\bbearer)\s+[A-Za-z0-9._~+/=-]{4,}[0-9][A-Za-z0-9._~+/=-]{4,}",
        "$1 [redacted]",
    ),
    (r"(?i)([a-z][a-z0-9+.-]*://)[^\s/@]+@", "$1"),
    (
        r"(?i)([a-z0-9_.-]*(?:secret|token|password|passwd|authorization|api[_-]?key|private[_-]?key|access[_-]?key))\s*[=:]\s*[A-Za-z0-9._~+/=-]{16,}",
        "$1=[redacted]",
    ),
    (
        r"(?i)(\bauthorization[ \t]*:[ \t]*)[A-Za-z][A-Za-z0-9-]*[ \t]+[A-Za-z0-9._~+/=-]{8,}[^\n]*",
        "$1[redacted]",
    ),
    (
        r"(?i)((?:secret|token|password|passwd|passphrase|credentials?|authorization|api[_-]?key|private[_-]?key|access[_-]?key)[ \t]*[=:][ \t]*)[^\s,;\x22'\n]+([,;\x22'\n]|$)",
        "$1[redacted]$2",
    ),
    (
        r"\b(?:gh[pousr]_|github_pat_|glpat-|xox[abposr]-|hf_|sk-|AKIA)[A-Za-z0-9_-]{8,}",
        REDACTED,
    ),
    (r"\bAIza[0-9A-Za-z_-]{20,}", REDACTED),
    (
        r"\beyJ[A-Za-z0-9_-]{4,}\.eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}",
        REDACTED,
    ),
    (r"\b(?:sk|pk|rk)_(?:live|test)_[A-Za-z0-9]{8,}", REDACTED),
    (r"(?i)(\bcookie\s*:\s*)[^\s=;]+=[^\n]*", "$1[redacted]"),
];

static CREDENTIAL_PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    CREDENTIAL_SHAPES
        .iter()
        .filter_map(|(pattern, replacement)| Regex::new(pattern).ok().map(|regex| (regex, *replacement)))
        .collect()
});

/// Whether the key and value of a manifest entry must be dropped.
pub(super) fn is_secret(key: &str, value: &Value) -> bool {
    let folded = fold(key);
    if HARMLESS_KEYS.contains(&folded.as_str()) {
        return !is_numeric(value);
    }
    spellings(&folded)
        .iter()
        .any(|spelling| names_secret(spelling, value))
}

fn names_secret(spelling: &str, value: &Value) -> bool {
    if EXACT_NAMES.contains(&spelling)
        || spelling == "pwd"
        || names_auth(spelling)
        || ALWAYS_STEMS.iter().any(|stem| spelling.contains(*stem))
    {
        return true;
    }
    TEXT_STEMS.iter().any(|stem| spelling.contains(*stem)) && holds_text(value)
}

fn spellings(folded: &str) -> Vec<String> {
    vec![
        folded.to_owned(),
        folded
            .chars()
            .filter(|character| !character.is_ascii_digit())
            .collect(),
        unleet(folded, 'i'),
        unleet(folded, 'l'),
    ]
}

fn unleet(folded: &str, one: char) -> String {
    folded
        .chars()
        .filter_map(|character| match character {
            '0' => Some('o'),
            '1' => Some(one),
            '3' => Some('e'),
            '4' => Some('a'),
            '5' => Some('s'),
            '7' => Some('t'),
            digit if digit.is_ascii_digit() => None,
            letter => Some(letter),
        })
        .collect()
}

/// Removes every secret key at any depth and redacts credential shapes in every string.
pub(super) fn strip_object(object: &mut Map<String, Value>, dropped: &mut Vec<String>) {
    let secret_keys: Vec<String> = object
        .iter()
        .filter(|(key, value)| is_secret(key, value))
        .map(|(key, _)| key.clone())
        .collect();
    for key in secret_keys {
        object.remove(&key);
        dropped.push(key);
    }
    for (key, value) in object.iter_mut() {
        strip_value(value, key, dropped);
    }
}

/// Redacts the credential shapes in a text field such as a prompt, recording its key when it changes.
pub(super) fn scrub_text(text: &str, key: &str, dropped: &mut Vec<String>) -> String {
    match redact(text, key) {
        Some(clean) => {
            dropped.push(key.to_owned());
            clean
        }
        None => text.to_owned(),
    }
}

fn fold(key: &str) -> String {
    key.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn names_auth(folded: &str) -> bool {
    folded.match_indices("auth").any(|(index, _)| {
        let after = folded.get(index.saturating_add(4)..).unwrap_or_default();
        !after.starts_with("or") || after.starts_with("orization")
    })
}

fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::String(text) => text.parse::<f64>().is_ok_and(f64::is_finite),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => false,
    }
}

fn holds_text(value: &Value) -> bool {
    match value {
        Value::String(_) => true,
        Value::Array(items) => items.iter().any(holds_text),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => false,
    }
}

fn strip_value(value: &mut Value, key: &str, dropped: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            if let Some(clean) = redact(text, key) {
                *text = clean;
                dropped.push(key.to_owned());
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_value(item, key, dropped);
            }
        }
        Value::Object(object) => strip_object(object, dropped),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn redact(text: &str, key: &str) -> Option<String> {
    let mut clean = if is_opaque_value(text) && !is_counter_key(key) {
        REDACTED.to_owned()
    } else {
        text.to_owned()
    };
    for (pattern, replacement) in CREDENTIAL_PATTERNS.iter() {
        clean = pattern.replace_all(&clean, *replacement).into_owned();
    }
    (clean != text).then_some(clean)
}

fn is_counter_key(key: &str) -> bool {
    HARMLESS_KEYS.contains(&fold(key).as_str())
}

fn is_opaque_value(text: &str) -> bool {
    is_hex_digest(text) || is_base64_blob(text)
}

fn is_hex_digest(text: &str) -> bool {
    text.len() >= 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_base64_blob(text: &str) -> bool {
    text.len() >= 24
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_'))
        && text.bytes().any(|byte| byte.is_ascii_lowercase())
        && text.bytes().any(|byte| byte.is_ascii_uppercase())
        && text.bytes().any(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests;
