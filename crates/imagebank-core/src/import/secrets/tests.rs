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
        ("cache_token", json!(0)),
        ("stop_token", json!("7")),
        ("sampling_token", json!(1.5)),
    ] {
        assert!(!is_secret(key, &value), "{key} should be kept");
    }
}

#[test]
fn ordinary_keys_are_kept() {
    for key in ["prompt", "seed", "keyboard", "monkey", "description"] {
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
    let (clean, dropped) = stripped(&json!({"note": "a task-manager with max_tokens=256 and desk lamps"}));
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
    for key in ["tokens", "max_tokens", "tokens_used", "tokens_count"] {
        assert!(!is_secret(key, &json!(3)), "{key} should be kept");
    }
    for key in ["authors", "author_name", "authority"] {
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

#[test]
fn digits_inside_secret_words_do_not_hide_them() {
    for key in [
        "api2key", "tok3n", "p4ssword", "pa55word", "s3cr3t", "api_k3y", "passw0rd",
    ] {
        assert!(is_secret(key, &json!("LEAK-1")), "{key} should be dropped");
    }
}

#[test]
fn harmless_keys_short_circuit_only_on_the_exact_folded_key() {
    assert!(!is_secret("tokens", &json!(3)));
    assert!(
        is_secret("t0kens", &json!("LEAK-1")),
        "a leet spelling of tokens is not exempt"
    );
}

#[test]
fn allowed_counter_keys_drop_an_opaque_string_value() {
    for key in ["prompttoken", "tokens", "maxtokens", "prompt_tokens"] {
        let (clean, dropped) = stripped(&json!({ key: "Zq8LmPw7RtYv9BnKx3Hd" }));
        assert!(
            !clean.to_string().contains("Zq8LmPw7RtYv9BnKx3Hd"),
            "{key} leaked"
        );
        assert_eq!(dropped, [key]);
    }
}

#[test]
fn allowed_counter_keys_keep_numbers_and_numeric_strings() {
    for (key, value) in [
        ("prompttoken", json!(5)),
        ("tokens", json!("42")),
        ("maxtokens", json!(256.5)),
        ("prompt_tokens", json!("1e3")),
    ] {
        let (clean, dropped) = stripped(&json!({ key: value.clone() }));
        assert_eq!(clean[key], value, "{key} should be kept");
        assert_eq!(dropped, Vec::<String>::new());
    }
}

#[test]
fn allowed_counter_keys_drop_non_numeric_values_whatever_their_type() {
    for value in [
        json!(null),
        json!(true),
        json!([1]),
        json!({"n": 1}),
        json!("inf"),
    ] {
        assert!(is_secret("tokens", &value), "{value} should be dropped");
    }
}

#[test]
fn a_secret_word_before_a_single_token_redacts_it_whatever_its_length() {
    for (text, leaked) in [
        ("password: hunter2", "hunter2"),
        ("db password: LEAK-HUNTER", "LEAK-HUNTER"),
        ("password=hunter2, next", "hunter2"),
        ("api_key: ab; done", "ab"),
        ("note token: X9\n", "X9"),
    ] {
        let (clean, dropped) = stripped(&json!({ "memo": text }));
        assert!(!clean.to_string().contains(leaked), "{text} leaked {leaked}");
        assert_eq!(dropped, ["memo"]);
    }
}

#[test]
fn a_secret_word_followed_by_prose_is_left_intact_at_any_length() {
    for text in [
        "a token: a gold coin on a table",
        "password: the gold key is here",
    ] {
        let (clean, dropped) = stripped(&json!({ "prompt": text }));
        assert_eq!(clean["prompt"], text);
        assert_eq!(dropped, Vec::<String>::new());
    }
}

#[test]
fn authorization_headers_with_any_scheme_are_redacted() {
    for (text, leaked) in [
        ("Authorization: Basic dXNlcjpwYXNzd29yZA==", "dXNlcjpwYXNzd29yZA"),
        (
            "authorization: Digest dXNlcm5hbWU9YWRtaW4=",
            "dXNlcm5hbWU9YWRtaW4",
        ),
        (
            "AUTHORIZATION: Digest username=\"admin\", realm=\"x\", nonce=\"abc\"",
            "admin",
        ),
        ("Authorization: Token ab12cd34ef56", "ab12cd34ef56"),
        (
            "Authorization: AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20260101",
            "AKIDEXAMPLE",
        ),
    ] {
        let (clean, dropped) = stripped(&json!({ "note": text }));
        assert!(!clean.to_string().contains(leaked), "{text} leaked {leaked}");
        assert_eq!(dropped, ["note"]);
    }
}

const SHA256_HEX: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const AWS_STYLE_BASE64: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

#[test]
fn an_opaque_hex_digest_is_redacted_under_an_innocent_key() {
    let (clean, dropped) = stripped(&json!({ "config": SHA256_HEX }));
    assert_eq!(clean, json!({ "config": "[redacted]" }));
    assert_eq!(dropped, ["config"]);
}

#[test]
fn an_opaque_base64_value_is_redacted_under_an_innocent_key() {
    let (clean, dropped) = stripped(&json!({ "config": AWS_STYLE_BASE64 }));
    assert_eq!(clean, json!({ "config": "[redacted]" }));
    assert_eq!(dropped, ["config"]);
}

#[test]
fn a_bearer_value_without_any_digit_is_redacted_whole() {
    let (clean, dropped) = stripped(&json!({ "bearerx": "Bearer LEAK-NODIGITabcdefghijk" }));
    assert!(!clean.to_string().contains("NODIGIT"), "{clean}");
    assert_eq!(dropped, ["bearerx"]);
}

#[test]
fn an_opaque_value_under_a_counter_key_keeps_its_numeric_string() {
    let digits = "1".repeat(40);
    let (clean, dropped) = stripped(&json!({ "maxtokens": digits }));
    assert_eq!(clean, json!({ "maxtokens": "1".repeat(40) }));
    assert_eq!(dropped, Vec::<String>::new());
}

#[test]
fn words_and_short_identifiers_are_not_opaque_tokens() {
    let untouched = [
        "internationalization",
        "Zq8LmPw7RtYv9BnKx3Hd",
        "a bearer carrying a sword across the hall",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "abcdefabcdefabcdefabcdefabcdefab-x",
    ];
    for text in untouched {
        let (clean, dropped) = stripped(&json!({ "name": text }));
        assert_eq!(clean, json!({ "name": text }), "{text} was changed");
        assert!(dropped.is_empty(), "{text} was dropped");
    }
}
