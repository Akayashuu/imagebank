use super::{Redaction, scrub_text};

fn scrubbed(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

#[test]
fn a_password_before_an_address_without_a_scheme_is_redacted() {
    let cases = [
        ("ssh admin:hunter2@10.0.0.5", "ssh admin:[redacted]@10.0.0.5"),
        (
            "db user:pw@db.internal:5432",
            "db user:[redacted]@db.internal:5432",
        ),
        ("bob:hunter2@db.example:5432", "bob:[redacted]@db.example:5432"),
        ("root:toor@localhost now", "root:[redacted]@localhost now"),
        ("deploy:x9y8z7@cache:6379", "deploy:[redacted]@cache:6379"),
        ("u:pw@[2001:db8::1]:22", "u:[redacted]@[2001:db8::1]:22"),
        ("DSN=app:pw@db.internal", "DSN=app:[redacted]@db.internal"),
        ("\"svc:pw@host.example\"", "\"svc:[redacted]@host.example\""),
        (
            "rsync /tmp/x:pw@host.example",
            "rsync /tmp/x:[redacted]@host.example",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(scrubbed(text), expected, "{text}");
    }
}

#[test]
fn a_password_holding_an_at_sign_or_a_colon_is_redacted_whole() {
    assert_eq!(
        scrubbed("ssh bob:x@y:w0rd@10.0.0.5 then"),
        "ssh bob:[redacted]@10.0.0.5 then"
    );
}

#[test]
fn a_label_glued_before_a_user_and_password_loses_both_after_it() {
    assert_eq!(
        scrubbed("conn:admin:pw@db.internal"),
        "conn:[redacted]@db.internal"
    );
}

#[test]
fn a_ratio_or_a_time_before_a_word_is_kept() {
    for text in [
        "ratio 3:2@60fps",
        "time 10:30@home",
        "16:9@1080p, cinematic",
        "1:1@2x scale",
        "meet 10:30@home.",
        "score 2:1@stadium tonight",
        "aspect 4:3@1.5x zoom",
        "user@host.example",
        "git@github.com:org/repo.git",
        "a:@host.example",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn an_address_after_a_mail_label_or_scheme_is_kept() {
    for text in [
        "mailto:bob@example.com",
        "email:bob@example.com",
        "Reply-To:bob@example.com",
        "sip:alice@voip.example",
        "xmpp:alice@chat.example",
        "see/mailto:bob@example.com",
        "contact/email:bob@example.com",
        "(mailto:bob@example.com)",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_second_scrub_of_a_redacted_schemeless_password_changes_nothing() {
    let once = scrubbed("ssh admin:hunter2@10.0.0.5 and db u:p@ss@db.internal:5432");
    assert_eq!(scrubbed(&once), once);
    let mut findings = Redaction::default();
    scrub_text(&once, &mut findings);
    assert_eq!(findings.redacted, 0);
}
