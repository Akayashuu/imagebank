use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

const REDACTED: &str = "[redacted]";

const SECRET_NAMES: [&str; 19] = [
    "secret",
    "token",
    "password",
    "passwd",
    "apikey",
    "api_key",
    "authorization",
    "cookie",
    "private_key",
    "access_key",
    "secret_key",
    "client_secret",
    "access_token",
    "refresh_token",
    "auth_token",
    "bearer_token",
    "id_token",
    "session_token",
    "api_token",
];

const SECRET_SUFFIXES: [&str; 6] = [
    "_secret",
    "_password",
    "_passwd",
    "_api_key",
    "_private_key",
    "_access_key",
];

const TOKEN_SUFFIX: &str = "_token";

const CREDENTIAL_SHAPES: [(&str, &str); 5] = [
    (r"(?i)(bearer)\s+[A-Za-z0-9._~+/=-]{6,}", "$1 [redacted]"),
    (r"(?i)([a-z][a-z0-9+.-]*://)[^\s/@]+@", "$1"),
    (
        r"(?i)([a-z0-9_.-]*(?:secret|token|password|passwd|authorization|api[_-]?key|private[_-]?key|access[_-]?key))\s*[=:]\s*[^,;&'\x22\n]+",
        "$1=[redacted]",
    ),
    (
        r"\b(?:gh[pousr]_|github_pat_|glpat-|xox[abposr]-|hf_|sk-|AKIA)[A-Za-z0-9_-]{8,}",
        REDACTED,
    ),
    (r"\bAIza[0-9A-Za-z_-]{20,}", REDACTED),
];

static CREDENTIAL_PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    CREDENTIAL_SHAPES
        .iter()
        .filter_map(|(pattern, replacement)| Regex::new(pattern).ok().map(|regex| (regex, *replacement)))
        .collect()
});

/// Whether the key and value of a manifest entry must be dropped.
pub(super) fn is_secret(key: &str, value: &Value) -> bool {
    let normalized = normalized_key(key);
    SECRET_NAMES.contains(&normalized.as_str())
        || SECRET_SUFFIXES.iter().any(|suffix| normalized.ends_with(suffix))
        || (normalized.ends_with(TOKEN_SUFFIX) && holds_text(value))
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
    match redact(text) {
        Some(clean) => {
            dropped.push(key.to_owned());
            clean
        }
        None => text.to_owned(),
    }
}

fn normalized_key(key: &str) -> String {
    let characters: Vec<char> = key.chars().collect();
    let mut normalized = String::with_capacity(key.len().saturating_add(4));
    for (index, &character) in characters.iter().enumerate() {
        if !character.is_alphanumeric() {
            push_separator(&mut normalized);
            continue;
        }
        let previous = index
            .checked_sub(1)
            .and_then(|before| characters.get(before))
            .copied();
        let next = characters.get(index.saturating_add(1)).copied();
        if character.is_uppercase() && starts_word(previous, next) {
            push_separator(&mut normalized);
        }
        normalized.extend(character.to_lowercase());
    }
    normalized.trim_matches('_').to_owned()
}

fn starts_word(previous: Option<char>, next: Option<char>) -> bool {
    match previous {
        Some(before) if before.is_lowercase() || before.is_ascii_digit() => true,
        Some(before) if before.is_uppercase() => next.is_some_and(char::is_lowercase),
        Some(_) | None => false,
    }
}

fn push_separator(text: &mut String) {
    if !text.is_empty() && !text.ends_with('_') {
        text.push('_');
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
            if let Some(clean) = redact(text) {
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

fn redact(text: &str) -> Option<String> {
    let mut clean = text.to_owned();
    for (pattern, replacement) in CREDENTIAL_PATTERNS.iter() {
        clean = pattern.replace_all(&clean, *replacement).into_owned();
    }
    (clean != text).then_some(clean)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn stripped(value: &Value) -> (Value, Vec<String>) {
        let mut object = value.as_object().cloned().unwrap_or_default();
        let mut dropped = Vec::new();
        strip_object(&mut object, &mut dropped);
        (Value::Object(object), dropped)
    }

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(CREDENTIAL_PATTERNS.len(), CREDENTIAL_SHAPES.len());
    }

    #[test]
    fn camel_case_and_separated_keys_are_split_into_words() {
        assert_eq!(normalized_key("clientSecret"), "client_secret");
        assert_eq!(normalized_key("accessToken"), "access_token");
        assert_eq!(normalized_key("githubToken"), "github_token");
        assert_eq!(normalized_key("APIKey"), "api_key");
        assert_eq!(normalized_key("x-api-key"), "x_api_key");
        assert_eq!(normalized_key("OPENAI_API_KEY"), "openai_api_key");
        assert_eq!(normalized_key("prompt_token"), "prompt_token");
    }

    #[test]
    fn camel_case_secret_keys_are_dropped_whatever_their_value() {
        for key in ["clientSecret", "accessToken", "secretKey", "APIKey", "dbPassword"] {
            assert!(is_secret(key, &json!("x")), "{key} should be dropped");
            assert!(
                is_secret(key, &json!(null)),
                "{key} should be dropped whatever its value"
            );
        }
        assert!(is_secret("githubToken", &json!("ghp_x")));
    }

    #[test]
    fn exact_secret_names_are_dropped_in_any_case_and_spelling() {
        for key in [
            "secret",
            "token",
            "password",
            "passwd",
            "api_key",
            "apikey",
            "authorization",
            "cookie",
            "private_key",
            "access_key",
            "secret_key",
            "client_secret",
            "API-Key",
            "Secret_Key",
            "Cookie",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn secret_suffixes_are_dropped() {
        for key in [
            "db_secret",
            "root_password",
            "openai_api_key",
            "ssh_private_key",
            "aws_access_key",
            "x-api-key",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn token_names_are_dropped_exactly() {
        for key in [
            "access_token",
            "refresh_token",
            "auth_token",
            "bearer_token",
            "id_token",
            "session_token",
            "api_token",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn provider_tokens_holding_text_are_dropped_including_arrays() {
        assert!(is_secret("github_token", &json!("ghp_x")));
        assert!(is_secret("github_token", &json!(["ghp_x"])));
        assert!(is_secret("gitlabToken", &json!("g")));
    }

    #[test]
    fn token_counts_and_flags_are_kept_whatever_the_key() {
        for (key, value) in [
            ("prompt_token", json!(5)),
            ("max_tokens", json!(256)),
            ("tokens_used", json!(3)),
            ("keyframe", json!(true)),
            ("cache_token", json!(false)),
            ("stop_token", json!(null)),
            ("sampling_token", json!([1])),
        ] {
            assert!(!is_secret(key, &value), "{key} should be kept");
        }
    }

    #[test]
    fn ordinary_keys_are_kept() {
        for key in [
            "prompt",
            "seed",
            "keyboard",
            "monkey",
            "tokens_count",
            "description",
        ] {
            assert!(!is_secret(key, &json!("value")), "{key} should be kept");
        }
    }

    #[test]
    fn secret_keys_are_dropped_at_any_depth_and_in_arrays() {
        let (clean, dropped) = stripped(&json!({
            "purpose": "pets",
            "nested": {"items": [{"password": "x", "keep": {"github_token": ["ghp_ARRAYLEAK"]}}]}
        }));
        let text = clean.to_string();
        assert!(!text.contains("password"));
        assert!(!text.contains("github_token"));
        assert_eq!(dropped, ["password", "github_token"]);
    }

    #[test]
    fn bearer_tokens_are_redacted_in_values() {
        let (clean, dropped) = stripped(&json!({"notes": "run with Authorization: Bearer ghp_VALUELEAK"}));
        assert!(!clean.to_string().contains("VALUELEAK"));
        assert_eq!(dropped, ["notes"]);
    }

    #[test]
    fn userinfo_is_removed_from_urls_and_the_url_is_kept() {
        let (clean, _) = stripped(&json!({"endpoint": "https://user:hunter2@example.com/x"}));
        assert_eq!(clean["endpoint"], "https://example.com/x");
    }

    #[test]
    fn key_value_pairs_with_secret_keys_are_redacted() {
        let (clean, _) = stripped(&json!({"env": "OPENAI_API_KEY=sk-live-VALUELEAK"}));
        assert!(!clean.to_string().contains("VALUELEAK"));
        assert_eq!(clean["env"], "OPENAI_API_KEY=[redacted]");
    }

    #[test]
    fn well_known_token_prefixes_are_redacted_in_values() {
        for token in [
            "ghp_abcdefghijk",
            "gho_abcdefghijk",
            "github_pat_abcdefghijk",
            "glpat-abcdefghijk",
            "xoxb-abcdefghijk",
            "hf_abcdefghijk",
            "sk-abcdefghijk",
            "sk-ant-abcdefghijk",
            "AKIAABCDEFGHIJKLMNOP",
            "AIzaSyABCDEFGHIJKLMNOPQRSTU",
        ] {
            let (clean, dropped) = stripped(&json!({"note": format!("use {token} now")}));
            assert!(!clean.to_string().contains(token), "{token} should be redacted");
            assert_eq!(dropped, ["note"]);
        }
    }

    #[test]
    fn plain_prose_and_counts_are_not_redacted() {
        let (clean, dropped) =
            stripped(&json!({"note": "a task-manager with max_tokens=256 and desk lamps"}));
        assert_eq!(clean["note"], "a task-manager with max_tokens=256 and desk lamps");
        assert_eq!(dropped, Vec::<String>::new());
    }

    #[test]
    fn scrub_text_redacts_a_prompt_and_records_its_key() {
        let mut dropped = Vec::new();
        let clean = scrub_text("Authorization: Bearer ghp_VALUELEAK", "prompt", &mut dropped);
        assert!(!clean.contains("VALUELEAK"));
        assert_eq!(dropped, ["prompt"]);
        assert_eq!(scrub_text("purple dice", "prompt", &mut dropped), "purple dice");
    }
}
