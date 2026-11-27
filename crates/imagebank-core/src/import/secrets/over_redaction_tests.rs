use serde_json::{Map, json};

use super::{Redaction, strip_object};

fn scrubbed(text: &str) -> String {
    let mut object = Map::new();
    object.insert("description".to_owned(), json!(text));
    let mut findings = Redaction::default();
    strip_object(&mut object, &mut findings);
    object["description"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn a_path_after_a_pwd_key_is_redacted_as_documented() {
    assert_eq!(scrubbed("pwd = /home/shan/dev"), "pwd = [redacted]");
}

#[test]
fn a_count_after_a_token_word_is_redacted_as_documented() {
    assert_eq!(
        scrubbed("Token: 12 tokens remain on the card."),
        "Token: [redacted]"
    );
}

#[test]
fn a_pass_prefix_in_a_name_value_is_redacted_as_documented() {
    assert_eq!(scrubbed("name: pass-through mode"), "name: pass-[redacted]");
}

#[test]
fn a_length_key_ending_in_password_is_redacted_as_documented() {
    assert_eq!(scrubbed("password_length = 12"), "password_[redacted]");
}

#[test]
fn an_address_whose_label_completes_a_secret_word_through_the_at_sign_is_redacted_as_documented() {
    assert_eq!(
        scrubbed("mail privat@key.dev, thanks"),
        "mail privat@key.[redacted]"
    );
}
