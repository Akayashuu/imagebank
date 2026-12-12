#[cfg(test)]
use std::cell::Cell;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use self::disguised_tokens::DisguisedTokens;
use self::reaching_shapes::ReachingShapes;

mod character_memo;
mod disguised_tokens;
mod keyed;
mod keyed_fold;
mod reaching_shapes;
mod wrapped_value;

const REDACTED: &str = "[redacted]";

#[cfg(test)]
thread_local! {
    pub(crate) static SCRUB_CALLS: Cell<usize> = const { Cell::new(0) };
    pub(crate) static SETTLE_PASSES: Cell<usize> = const { Cell::new(0) };
    pub(crate) static SETTLE_CAP_HITS: Cell<usize> = const { Cell::new(0) };
}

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
        r"(?i)(\bauthorization[ \t]*:[ \t]*)[A-Za-z][A-Za-z0-9-]*[ \t]+[A-Za-z0-9._~+/=-]{8,}[^\n]*",
        "$1[redacted]",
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

static REACHING_SHAPES: LazyLock<ReachingShapes> = LazyLock::new(ReachingShapes::compile);

static DISGUISED_TOKENS: LazyLock<DisguisedTokens> = LazyLock::new(DisguisedTokens::compile);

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

const MAX_REDACTION_PASSES: usize = 8;

pub(crate) fn scrub_text(text: &str, findings: &mut Redaction) -> String {
    #[cfg(test)]
    SCRUB_CALLS.with(|count| count.set(count.get().saturating_add(1)));
    let Some(mut clean) = redact(text) else {
        return text.to_owned();
    };
    findings.redacted = findings.redacted.saturating_add(1);
    let mut passes = 1;
    while passes < MAX_REDACTION_PASSES {
        passes = passes.saturating_add(1);
        let Some(next) = redact(&clean) else {
            #[cfg(test)]
            record_settling(passes, false);
            return clean;
        };
        clean = next;
    }
    #[cfg(test)]
    record_settling(passes, true);
    clean
}

#[cfg(test)]
fn record_settling(passes: usize, capped: bool) {
    SETTLE_PASSES.with(|max| max.set(max.get().max(passes)));
    if capped {
        SETTLE_CAP_HITS.with(|hits| hits.set(hits.get().saturating_add(1)));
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
    let unmasked = DISGUISED_TOKENS.redact(text);
    let source = unmasked.as_deref().unwrap_or(text);
    let mut clean = if is_opaque_value(source) {
        REDACTED.to_owned()
    } else {
        source.to_owned()
    };
    for (pattern, replacement) in CREDENTIAL_PATTERNS.iter() {
        clean = pattern.replace_all(&clean, *replacement).into_owned();
    }
    if let Some(keyed) = REACHING_SHAPES.redact_with_keyed_values(&clean) {
        clean = keyed;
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
mod capital_run_key_tests;
#[cfg(test)]
mod compatibility_symbol_tests;
#[cfg(test)]
mod dash_joiner_tests;
#[cfg(test)]
mod digit_look_alike_tests;
#[cfg(test)]
mod digit_run_key_tests;
#[cfg(test)]
mod disguised_token_tests;
#[cfg(test)]
mod folded_letter_suffix_tests;
#[cfg(test)]
mod folded_piece_key_tests;
#[cfg(test)]
mod folded_suffix_key_tests;
#[cfg(test)]
mod glued_confusable_key_tests;
#[cfg(test)]
mod glued_pass_word_tests;
#[cfg(test)]
mod glued_token_tests;
#[cfg(test)]
mod idempotence_tests;
#[cfg(test)]
mod ignorable_glue_key_tests;
#[cfg(test)]
mod keyed_reference_tests;
#[cfg(test)]
mod keyed_scale_tests;
#[cfg(test)]
mod leet_camel_key_tests;
#[cfg(test)]
mod multi_line_tests;
#[cfg(test)]
mod nested_key_tests;
#[cfg(test)]
mod ordinary_suffix_key_tests;
#[cfg(test)]
mod over_redaction_tests;
#[cfg(test)]
mod pem_tests;
#[cfg(test)]
mod prefix_scan_tests;
#[cfg(test)]
mod prefixed_token_tests;
#[cfg(test)]
mod prose_punctuation_tests;
#[cfg(test)]
mod quote_letter_tests;
#[cfg(test)]
mod repetition_mark_key_tests;
#[cfg(test)]
mod schemeless_userinfo_tests;
#[cfg(test)]
mod script_glued_key_tests;
#[cfg(test)]
mod separator_tests;
#[cfg(test)]
mod skeleton_case_key_tests;
#[cfg(test)]
mod skeleton_mark_key_tests;
#[cfg(test)]
mod suffix_end_key_tests;
#[cfg(test)]
mod suffixed_key_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unspaced_letter_key_tests;
#[cfg(test)]
mod url_userinfo_tests;
#[cfg(test)]
mod wrapped_value_tests;
