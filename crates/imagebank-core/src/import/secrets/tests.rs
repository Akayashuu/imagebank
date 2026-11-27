use serde_json::json;

use super::*;

const SHA256_HEX: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const AWS_STYLE_BASE64: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

const UNKNOWN_KEYS: &[&str] = &[
    "clientSecret",
    "accessToken",
    "secretKey",
    "APIKey",
    "dbPassword",
    "password",
    "passwd",
    "api_key",
    "authorization",
    "cookie",
    "private_key",
    "x-api-key",
    "openai_api_key",
    "db_secret",
    "root_password",
    "tokens",
    "max_tokens",
    "tokens_used",
    "prompt_token",
    "cache_token",
    "auth",
    "authMode",
    "authentication",
    "oauth",
    "session",
    "sessionId",
    "tokenCount",
    "authors",
    "author_name",
    "pwd",
    "credentials",
    "signing_key",
    "keyboard",
    "monkey",
    "version",
    "api2key",
    "tok3n",
    "p4ssword",
    "t0kens",
    "p@ssw0rd",
    "$ecret",
    "p\u{0430}ssword",
    "\u{0430}pikey",
    "\u{ff50}\u{ff41}\u{ff53}\u{ff53}\u{ff57}\u{ff4f}\u{ff52}\u{ff44}",
];

fn stripped(value: &Value) -> (Value, Redaction) {
    let mut object = value.as_object().cloned().unwrap_or_default();
    let mut findings = Redaction::default();
    strip_object(&mut object, &mut findings);
    (Value::Object(object), findings)
}

fn scrubbed(text: &str) -> (String, Redaction) {
    let (clean, findings) = stripped(&json!({ "description": text }));
    (
        clean["description"].as_str().unwrap_or_default().to_owned(),
        findings,
    )
}

#[test]
fn every_pattern_compiles() {
    assert_eq!(CREDENTIAL_PATTERNS.len(), CREDENTIAL_SHAPES.len());
}

#[test]
fn keys_are_folded_before_matching() {
    assert_eq!(folded_key("Image_Size").as_deref(), Some("imagesize"));
    assert_eq!(
        folded_key("negative-description").as_deref(),
        Some("negativedescription")
    );
    assert_eq!(folded_key("p\u{0430}ssword"), None);
}

#[test]
fn allowed_keys_are_kept_in_any_spelling() {
    for key in [
        "Seed",
        "image_size",
        "negative-description",
        "modelName",
        "PROMPT",
        "Steps",
    ] {
        assert!(is_allowed_key(key), "{key} should be kept");
    }
    let (clean, findings) = stripped(&json!({"Seed": 7, "image_size": "512x512", "modelName": "v3"}));
    assert_eq!(
        clean,
        json!({"Seed": 7, "image_size": "512x512", "modelName": "v3"})
    );
    assert_eq!(findings, Redaction::default());
}

#[test]
fn every_key_outside_the_allowlist_is_dropped_whatever_its_value() {
    for key in UNKNOWN_KEYS {
        for value in [json!("x"), json!(null), json!(5), json!(["a"])] {
            let (clean, findings) = stripped(&json!({ *key: value }));
            assert!(clean.get(*key).is_none(), "{key} was kept");
            assert_eq!(findings.dropped, 1);
        }
    }
}

#[test]
fn unknown_keys_are_dropped_at_any_depth_and_in_arrays() {
    let (clean, findings) = stripped(&json!({"prompt": "pets", "steps": [{"password": "x", "seed": 3}]}));
    assert_eq!(clean, json!({"prompt": "pets", "steps": [{"seed": 3}]}));
    assert_eq!(findings.dropped, 1);
}

#[test]
fn a_nested_object_under_an_unknown_key_goes_with_it() {
    let (clean, findings) = stripped(&json!({"options": {"seed": 3}}));
    assert_eq!(clean, json!({}));
    assert_eq!(findings.dropped, 1);
}

#[test]
fn a_digit_only_seed_is_kept_whatever_its_length() {
    let (clean, findings) = stripped(&json!({ "seed": "1".repeat(34), "steps": "2".repeat(40) }));
    assert_eq!(clean, json!({ "seed": "1".repeat(34), "steps": "2".repeat(40) }));
    assert_eq!(findings.dropped + findings.redacted, 0);
}

#[test]
fn bearer_tokens_are_redacted_in_values() {
    let (clean, findings) = scrubbed("run with Authorization: Bearer ghp_VALUELEAK");
    assert!(!clean.contains("VALUELEAK"));
    assert_eq!(findings.dropped + findings.redacted, 1);
}

#[test]
fn userinfo_is_removed_from_urls_and_the_url_is_kept() {
    let (clean, _) = scrubbed("https://user:hunter2@example.com/x");
    assert_eq!(clean, "https://example.com/x");
}

#[test]
fn key_value_pairs_with_secret_names_are_redacted() {
    let (clean, _) = scrubbed("OPENAI_API_KEY=sk-live-VALUELEAK");
    assert_eq!(clean, "OPENAI_API_KEY=[redacted]");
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
        let (clean, findings) = scrubbed(&format!("use {token} now"));
        assert!(!clean.contains(token), "{token} should be redacted");
        assert_eq!(findings.dropped + findings.redacted, 1);
    }
}

#[test]
fn plain_prose_and_counts_are_not_redacted() {
    let (clean, findings) = scrubbed("a task-manager with max_tokens=256 and desk lamps");
    assert_eq!(clean, "a task-manager with max_tokens=256 and desk lamps");
    assert_eq!(findings.dropped + findings.redacted, 0);
}

#[test]
fn scrub_text_redacts_a_prompt_and_records_its_key() {
    let mut findings = Redaction::default();
    let clean = scrub_text("Authorization: Bearer ghp_VALUELEAK", &mut findings);
    assert!(!clean.contains("VALUELEAK"));
    assert_eq!(findings.dropped + findings.redacted, 1);
    assert_eq!(scrub_text("purple dice", &mut findings), "purple dice");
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
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text} should be redacted");
        assert_eq!(findings.dropped + findings.redacted, 1);
    }
}

#[test]
fn english_prose_with_secret_words_is_left_intact() {
    for text in [
        "a bearer carrying a sword across the hall",
        "my db password is hunter2",
        "the cookie: a chocolate chip on a plate",
    ] {
        let (clean, findings) = scrubbed(text);
        assert_eq!(clean, text);
        assert_eq!(
            findings.dropped + findings.redacted,
            0,
            "{text} should not be recorded"
        );
    }
}

#[test]
fn a_bearer_header_with_a_token_shaped_value_is_still_redacted() {
    let (clean, findings) = scrubbed("Authorization: Bearer abc123def456ghi789");
    assert!(!clean.contains("abc123def456"));
    assert_eq!(findings.dropped + findings.redacted, 1);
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
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text} leaked {leaked}");
        assert_eq!(findings.dropped + findings.redacted, 1);
    }
}

#[test]
fn a_secret_word_followed_by_prose_redacts_the_rest_of_the_line() {
    for (text, leaked) in [
        ("a token: a gold coin on a table", "gold coin"),
        ("password: the gold key is here", "gold key"),
        ("password: correct horse battery staple", "horse battery"),
    ] {
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text:?} leaked {leaked}: {clean:?}");
        assert_eq!(findings.dropped + findings.redacted, 1, "{text:?}");
    }
}

fn assert_keyed_secret_redacted(text: &str, leaked: &str) {
    let (clean, findings) = scrubbed(text);
    assert!(!clean.contains(leaked), "{text:?} leaked {leaked}: {clean:?}");
    assert_eq!(findings.dropped.saturating_add(findings.redacted), 1, "{text:?}");
}

#[test]
fn combining_marks_in_a_secret_key_are_ignored() {
    assert_keyed_secret_redacted("p\u{e1}ssword=LEAKG2A", "LEAKG2A");
    assert_keyed_secret_redacted("pa\u{301}ssword=LEAKG2B", "LEAKG2B");
}

#[test]
fn a_newline_inside_a_secret_key_is_ignored() {
    assert_keyed_secret_redacted("pass\nword=LEAKG2C", "LEAKG2C");
}

#[test]
fn an_escaped_quote_inside_a_quoted_value_does_not_end_it() {
    assert_keyed_secret_redacted(r#"password="ab\"LEAKG2D""#, "LEAKG2D");
}

#[test]
fn a_newline_inside_a_quoted_secret_value_does_not_end_it() {
    assert_keyed_secret_redacted("password: \"ab\nLEAKG2E\"", "LEAKG2E");
}

#[test]
fn a_fullwidth_colon_separates_a_secret_key() {
    assert_keyed_secret_redacted("password\u{ff1a}LEAKG2F", "LEAKG2F");
}

#[test]
fn a_fullwidth_equals_sign_separates_a_secret_key() {
    assert_keyed_secret_redacted("password \u{ff1d} LEAKG2G", "LEAKG2G");
}

#[test]
fn a_ratio_sign_separates_a_secret_key() {
    assert_keyed_secret_redacted("password\u{2236}LEAKG4A", "LEAKG4A");
    assert_keyed_secret_redacted("apikey\u{2236}LEAKG4B", "LEAKG4B");
    assert_keyed_secret_redacted("\"api_key\"\u{2236}\"LEAKG4C\"", "LEAKG4C");
}

#[test]
fn colon_and_equals_look_alikes_separate_a_secret_key() {
    for separator in ['\u{2237}', '\u{a789}', '\u{2f8}', '\u{fe55}'] {
        let text = format!("password{separator}LEAKG4D");
        assert_keyed_secret_redacted(&text, "LEAKG4D");
    }
}

#[test]
fn tag_characters_inside_a_secret_key_are_ignored() {
    assert_keyed_secret_redacted("api\u{e0001}key = LEAKG5A", "LEAKG5A");
    assert_keyed_secret_redacted("\"api\u{e0020}key\"\t:'LEAKG5B'", "LEAKG5B");
    assert_keyed_secret_redacted("api\u{fe0f}key=LEAKG5C", "LEAKG5C");
}

#[test]
fn a_spacing_mark_after_a_secret_key_is_a_separator() {
    assert_keyed_secret_redacted("apikey\u{1d280}LEAKG5D", "LEAKG5D");
    assert_keyed_secret_redacted("password\u{1ce1}LEAKG5E", "LEAKG5E");
    assert_keyed_secret_redacted("apikey\u{11838}LEAKG5F", "LEAKG5F");
}

#[test]
fn a_no_break_space_before_the_separator_is_ignored() {
    assert_keyed_secret_redacted("password\u{a0}=LEAKG2H", "LEAKG2H");
}

#[test]
fn a_literal_unicode_escape_in_a_secret_key_is_decoded() {
    assert_keyed_secret_redacted("\\u0070assword=LEAKG2I", "LEAKG2I");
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
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text} leaked {leaked}");
        assert_eq!(findings.dropped + findings.redacted, 1);
    }
}

#[test]
fn an_opaque_hex_digest_is_redacted_under_an_allowed_key() {
    let (clean, findings) = scrubbed(SHA256_HEX);
    assert_eq!(clean, "[redacted]");
    assert_eq!(findings.dropped + findings.redacted, 1);
}

#[test]
fn an_opaque_base64_value_is_redacted_under_an_allowed_key() {
    let (clean, _) = scrubbed(AWS_STYLE_BASE64);
    assert_eq!(clean, "[redacted]");
}

#[test]
fn a_bearer_value_without_any_digit_is_redacted_whole() {
    let (clean, findings) = scrubbed("Bearer LEAK-NODIGITabcdefghijk");
    assert!(!clean.contains("NODIGIT"), "{clean}");
    assert_eq!(findings.dropped + findings.redacted, 1);
}

#[test]
fn words_and_short_identifiers_are_not_opaque_tokens() {
    for text in [
        "internationalization",
        "Zq8LmPw7RtYv9BnKx3Hd",
        "a bearer carrying a sword across the hall",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "abcdefabcdefabcdefabcdefabcdefab-x",
    ] {
        let (clean, findings) = scrubbed(text);
        assert_eq!(clean, text, "{text} was changed");
        assert_eq!(findings.dropped + findings.redacted, 0, "{text} was recorded");
    }
}

#[test]
fn point_coordinates_are_kept_only_under_window_or_mask() {
    let (clean, findings) = stripped(&json!({
        "x": 1,
        "window": {"x": 2, "y": 3, "size": 4},
        "mask": {"x": 5, "y": 6},
        "style": {"x": 7, "y": 8, "size": 9},
    }));
    assert_eq!(clean["window"], json!({"x": 2, "y": 3, "size": 4}));
    assert_eq!(clean["mask"], json!({"x": 5, "y": 6}));
    assert_eq!(clean["style"], json!({"size": 9}));
    assert!(clean.get("x").is_none());
    assert_eq!(findings.dropped, 3);
}

#[test]
fn an_object_emptied_by_filtering_is_dropped_not_stored() {
    let (clean, findings) = stripped(&json!({
        "tool": {"script": "batch.mjs"},
        "style": {"palette": true, "subject": {"script": "x"}},
        "candidates": [{"script": "y"}, "a.png"],
        "kind": {},
    }));
    assert_eq!(
        clean,
        json!({"style": {"palette": true}, "candidates": ["a.png"]})
    );
    assert_eq!(findings.dropped, 7);
}

#[test]
fn a_quoted_secret_name_with_a_quoted_value_is_redacted() {
    let (clean, _) = scrubbed(r#""password": "hunter2 VALUELEAK""#);
    assert!(!clean.contains("VALUELEAK"), "{clean}");
}

#[test]
fn spaces_around_the_separator_and_a_single_quoted_value_are_redacted() {
    let (clean, _) = scrubbed("token   =   'two words VALUELEAK'");
    assert!(!clean.contains("VALUELEAK"), "{clean}");
}

#[test]
fn a_quoted_secret_name_with_an_unquoted_short_value_is_redacted() {
    let (clean, _) = scrubbed(r"'api_key' = VALUELEAK");
    assert!(!clean.contains("VALUELEAK"), "{clean}");
}

#[test]
fn pwd_and_pass_are_secret_words_when_they_are_whole_words() {
    for (text, leaked) in [
        ("pwd: LEAKPWD", "LEAKPWD"),
        ("db_pass=LEAKPASS", "LEAKPASS"),
        ("pass: LEAKPASS2, next", "LEAKPASS2"),
    ] {
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text} leaked {leaked}");
        assert_eq!(findings.dropped + findings.redacted, 1);
    }
}

#[test]
fn words_that_only_contain_pass_are_left_intact() {
    for text in ["passage: the gold key", "compass: north", "compass=north"] {
        let (clean, findings) = scrubbed(text);
        assert_eq!(clean, text);
        assert_eq!(findings.dropped + findings.redacted, 0);
    }
}

#[test]
fn secret_words_are_matched_through_folded_key_names() {
    for (text, leaked) in [
        ("p\u{0430}ssword=LEAKHUNTER2", "LEAKHUNTER2"),
        (
            "\u{ff50}\u{ff41}\u{ff53}\u{ff53}\u{ff57}\u{ff4f}\u{ff52}\u{ff44}=LEAKHUNTER2",
            "LEAKHUNTER2",
        ),
        ("password\u{200b}=LEAKHUNTER2", "LEAKHUNTER2"),
        ("password:\nleakhunter", "leakhunter"),
        ("pass_word: LEAKHUNTER2", "LEAKHUNTER2"),
        ("pass-word=LEAKHUNTER2", "LEAKHUNTER2"),
        ("p.a.s.s=LEAKHUNTER2", "LEAKHUNTER2"),
        ("api key: LEAKHUNTER2", "LEAKHUNTER2"),
        ("api.key=LEAKHUNTER2", "LEAKHUNTER2"),
        ("password:LEAKHUNTER2 trailing words", "LEAKHUNTER2"),
    ] {
        let (clean, findings) = scrubbed(text);
        assert!(!clean.contains(leaked), "{text:?} leaked {leaked}");
        assert_eq!(findings.dropped + findings.redacted, 1, "{text:?}");
    }
}

#[test]
fn a_word_that_only_ends_in_pass_is_not_a_secret_key() {
    for text in ["my mypass note, nothing to hide", "bypass: the lock is open"] {
        let (clean, findings) = scrubbed(text);
        assert_eq!(clean, text);
        assert_eq!(findings.dropped + findings.redacted, 0);
    }
}
