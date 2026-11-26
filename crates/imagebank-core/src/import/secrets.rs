use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

const REDACTED: &str = "[redacted]";

const ALLOWED_KEYS: &[&str] = &[
    "action",
    "description",
    "detail",
    "direction",
    "frame",
    "guidance",
    "height",
    "imagesize",
    "model",
    "modelname",
    "name",
    "negative",
    "negativedescription",
    "outline",
    "outputsize",
    "palette",
    "prompt",
    "purpose",
    "seed",
    "shading",
    "size",
    "steps",
    "style",
    "subject",
    "view",
    "width",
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

/// What a manifest lost: the keys dropped with their values, and the keys whose text was redacted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Findings {
    pub(super) dropped: Vec<String>,
    pub(super) redacted: Vec<String>,
}

impl Findings {
    pub(super) fn names(&self) -> Vec<String> {
        self.dropped.iter().chain(&self.redacted).cloned().collect()
    }
}

pub(super) fn is_allowed_key(key: &str) -> bool {
    folded_key(key).is_some_and(|folded| ALLOWED_KEYS.contains(&folded.as_str()))
}

fn folded_key(key: &str) -> Option<String> {
    key.is_ascii().then(|| {
        key.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|character| character.to_ascii_lowercase())
            .collect()
    })
}

pub(super) fn strip_object(object: &mut Map<String, Value>, findings: &mut Findings) {
    let unknown: Vec<String> = object
        .keys()
        .filter(|key| !is_allowed_key(key))
        .cloned()
        .collect();
    for key in unknown {
        object.remove(&key);
        findings.dropped.push(key);
    }
    for (key, value) in object.iter_mut() {
        strip_value(value, key, findings);
    }
}

/// Redacts the credential shapes in a text field such as a prompt, recording its key when it changes.
pub(super) fn scrub_text(text: &str, key: &str, findings: &mut Findings) -> String {
    match redact(text) {
        Some(clean) => {
            findings.redacted.push(key.to_owned());
            clean
        }
        None => text.to_owned(),
    }
}

fn strip_value(value: &mut Value, key: &str, findings: &mut Findings) {
    match value {
        Value::String(text) => {
            if let Some(clean) = redact(text) {
                *text = clean;
                findings.redacted.push(key.to_owned());
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_value(item, key, findings);
            }
        }
        Value::Object(object) => strip_object(object, findings),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn redact(text: &str) -> Option<String> {
    let mut clean = if is_opaque_value(text) {
        REDACTED.to_owned()
    } else {
        text.to_owned()
    };
    for (pattern, replacement) in CREDENTIAL_PATTERNS.iter() {
        clean = pattern.replace_all(&clean, *replacement).into_owned();
    }
    (clean != text).then_some(clean)
}

fn is_opaque_value(text: &str) -> bool {
    is_hex_digest(text) || is_base64_blob(text)
}

fn is_hex_digest(text: &str) -> bool {
    text.len() >= 32
        && text.bytes().all(|byte| byte.is_ascii_hexdigit())
        && text.bytes().any(|byte| byte.is_ascii_alphabetic())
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
