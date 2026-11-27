use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

const REDACTED: &str = "[redacted]";

const ALLOWED_KEYS: &[&str] = &[
    "action",
    "batch",
    "candidategrid",
    "candidates",
    "client",
    "clientversion",
    "colorpalette",
    "date",
    "delayms",
    "description",
    "detail",
    "direction",
    "first",
    "firstframe",
    "frame",
    "framecount",
    "frames",
    "framesrendered",
    "grid",
    "guidance",
    "height",
    "imagesize",
    "kept",
    "kind",
    "last",
    "lastframe",
    "mask",
    "method",
    "model",
    "modelname",
    "name",
    "negative",
    "negativedescription",
    "nobackground",
    "outline",
    "output",
    "outputsize",
    "palette",
    "postprocess",
    "postprocessing",
    "prompt",
    "purpose",
    "seed",
    "shading",
    "size",
    "source",
    "steps",
    "style",
    "styleimage",
    "subject",
    "textguidancescale",
    "tier",
    "tool",
    "view",
    "width",
    "window",
];

const POINT_PARENTS: &[&str] = &["mask", "window"];

const POINT_KEYS: &[&str] = &["x", "y"];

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

/// How many keys were dropped and how many values redacted, never their names.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Redaction {
    /// Keys dropped outside the allowlist, with their values.
    pub dropped: u64,
    /// Values redacted as credentials, the keys kept.
    pub redacted: u64,
}

pub(super) fn is_allowed_key(key: &str) -> bool {
    folded_key(key).is_some_and(|folded| ALLOWED_KEYS.contains(&folded.as_str()))
}

fn is_allowed(parent: Option<&str>, key: &str) -> bool {
    is_allowed_key(key) || (parent.is_some_and(is_point_parent) && is_point_key(key))
}

fn is_point_parent(parent: &str) -> bool {
    folded_key(parent).is_some_and(|folded| POINT_PARENTS.contains(&folded.as_str()))
}

fn is_point_key(key: &str) -> bool {
    folded_key(key).is_some_and(|folded| POINT_KEYS.contains(&folded.as_str()))
}

fn folded_key(key: &str) -> Option<String> {
    key.is_ascii().then(|| {
        key.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|character| character.to_ascii_lowercase())
            .collect()
    })
}

pub(crate) fn strip_object(object: &mut Map<String, Value>, findings: &mut Redaction) {
    strip_fields(object, None, findings);
}

fn strip_fields(object: &mut Map<String, Value>, parent: Option<&str>, findings: &mut Redaction) {
    let unknown: Vec<String> = object
        .keys()
        .filter(|key| !is_allowed(parent, key))
        .cloned()
        .collect();
    for key in unknown {
        object.remove(&key);
        findings.dropped = findings.dropped.saturating_add(1);
    }
    let emptied: Vec<String> = object
        .iter_mut()
        .filter_map(|(key, value)| strip_value(value, Some(key.as_str()), findings).then(|| key.clone()))
        .collect();
    for key in emptied {
        object.remove(&key);
        findings.dropped = findings.dropped.saturating_add(1);
    }
}

/// Redacts the credential shapes in a text field such as a prompt, counting each redaction.
pub(crate) fn scrub_text(text: &str, findings: &mut Redaction) -> String {
    match redact(text) {
        Some(clean) => {
            findings.redacted = findings.redacted.saturating_add(1);
            clean
        }
        None => text.to_owned(),
    }
}

fn strip_value(value: &mut Value, key: Option<&str>, findings: &mut Redaction) -> bool {
    match value {
        Value::String(text) => {
            if let Some(clean) = redact(text) {
                *text = clean;
                findings.redacted = findings.redacted.saturating_add(1);
            }
            false
        }
        Value::Array(items) => {
            items.retain_mut(|item| {
                let emptied = strip_value(item, key, findings);
                if emptied {
                    findings.dropped = findings.dropped.saturating_add(1);
                }
                !emptied
            });
            false
        }
        Value::Object(object) => {
            strip_fields(object, key, findings);
            object.is_empty()
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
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
