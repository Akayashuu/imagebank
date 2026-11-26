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
        return false;
    }
    if EXACT_NAMES.contains(&folded.as_str())
        || folded == "pwd"
        || names_auth(&folded)
        || ALWAYS_STEMS.iter().any(|stem| folded.contains(*stem))
    {
        return true;
    }
    TEXT_STEMS.iter().any(|stem| folded.contains(*stem)) && holds_text(value)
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
    fn keys_are_folded_before_matching() {
        assert_eq!(fold("clientSecret"), "clientsecret");
        assert_eq!(fold("x-api-key"), "xapikey");
        assert_eq!(fold("GitHub_Token"), "githubtoken");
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

    #[test]
    fn compound_keys_without_word_breaks_are_dropped() {
        for key in [
            "dbpassword",
            "githubtoken",
            "clientsecret",
            "SECRETKEY",
            "tokenvalue",
            "passphrase",
            "credentials",
            "pwd",
            "signing_key",
            "DBPASSWORD",
            "GitHubToken",
            "PWD",
        ] {
            assert!(is_secret(key, &json!("LEAK-1")), "{key} should be dropped");
        }
    }

    #[test]
    fn harmless_token_counts_and_authors_survive_the_stems() {
        for key in [
            "tokens",
            "max_tokens",
            "tokens_used",
            "tokens_count",
            "authors",
            "author_name",
            "authority",
        ] {
            assert!(!is_secret(key, &json!("kept")), "{key} should be kept");
        }
    }

    #[test]
    fn jwts_provider_keys_and_cookie_headers_are_redacted_in_values() {
        for (text, leaked) in [
            (
                "token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dozjgNryP4J3jVmNHl0w5N",
                "eyJzdWIiOiIxMjM0",
            ),
            ("key sk_live_4eC39HqLyjWDarjtT1zdp7dc", "4eC39HqLyjWDarjtT1zdp7dc"),
            ("key sk_test_4eC39HqLyjWDarjtT1zdp7dc", "4eC39HqLyjWDarjtT1zdp7dc"),
            ("key pk_live_4eC39HqLyjWDarjtT1zdp7dc", "4eC39HqLyjWDarjtT1zdp7dc"),
            ("key rk_live_4eC39HqLyjWDarjtT1zdp7dc", "4eC39HqLyjWDarjtT1zdp7dc"),
            ("Cookie: session=abc123; theme=dark", "abc123"),
        ] {
            let (clean, dropped) = stripped(&json!({"note": text}));
            assert!(!clean.to_string().contains(leaked), "{text} should be redacted");
            assert_eq!(dropped, ["note"]);
        }
    }

    #[test]
    fn english_prose_with_secret_words_is_left_intact() {
        for text in [
            "a token: a gold coin on a table",
            "a bearer carrying a sword across the hall",
            "my db password is hunter2",
            "the cookie: a chocolate chip on a plate",
        ] {
            let (clean, dropped) = stripped(&json!({"prompt": text}));
            assert_eq!(clean["prompt"], text);
            assert!(dropped.is_empty(), "{text} should not be recorded");
        }
    }

    #[test]
    fn a_bearer_header_with_a_token_shaped_value_is_still_redacted() {
        let (clean, dropped) = stripped(&json!({"prompt": "Authorization: Bearer abc123def456ghi789"}));
        assert!(!clean.to_string().contains("abc123def456"));
        assert_eq!(dropped, ["prompt"]);
    }
}
