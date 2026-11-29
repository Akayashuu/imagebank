use std::cell::Cell;

use super::reaching_shapes::APPLIED_REWRITES;
use super::{DISGUISED_TOKENS, Redaction, scrub_text};

fn scrubbed(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

#[test]
fn a_user_and_password_before_an_address_without_a_scheme_are_redacted() {
    let cases = [
        ("ssh admin:hunter2@10.0.0.5", "ssh [redacted]@10.0.0.5"),
        ("db user:pw@db.internal:5432", "db [redacted]@db.internal:5432"),
        ("bob:hunter2@db.example:5432", "[redacted]@db.example:5432"),
        ("root:toor@localhost now", "[redacted]@localhost now"),
        ("deploy:x9y8z7@cache:6379", "[redacted]@cache:6379"),
        ("u:pw@[2001:db8::1]:22", "[redacted]@[2001:db8::1]:22"),
        ("DSN=app:pw@db.internal", "DSN=[redacted]@db.internal"),
        ("\"svc:pw@host.example\"", "\"[redacted]@host.example\""),
        (
            "rsync /tmp/x:pw@host.example",
            "rsync /tmp/[redacted]@host.example",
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
        "ssh [redacted]@10.0.0.5 then"
    );
}

#[test]
fn a_label_glued_before_a_user_and_password_is_redacted_with_them() {
    assert_eq!(scrubbed("conn:admin:pw@db.internal"), "[redacted]@db.internal");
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

#[test]
fn a_second_scrub_rewrites_no_redacted_shape_again() {
    APPLIED_REWRITES.with(|count| count.set(0));
    let once = scrubbed("ssh admin:hunter2@10.0.0.5 then https://a/c?sig=Zq7LeakMark9 done");
    assert!(APPLIED_REWRITES.with(Cell::get) > 0);
    APPLIED_REWRITES.with(|count| count.set(0));
    assert_eq!(scrubbed(&once), once);
    assert_eq!(APPLIED_REWRITES.with(Cell::get), 0);
    for text in ["https\u{ff1a}//u:p@h.io", "https\u{ff1a}//u@h.io"] {
        let redacted_url = scrubbed(text);
        assert_eq!(redacted_url, "https\u{ff1a}//[redacted]@h.io");
        assert_eq!(DISGUISED_TOKENS.redact(&redacted_url), None, "{text}");
        assert_eq!(scrubbed(&redacted_url), redacted_url);
    }
}

#[test]
fn a_disguised_user_separator_or_host_does_not_hide_a_password() {
    let cases = [
        ("ssh jos\u{e9}:hunter2@10.0.0.5", "ssh [redacted]@10.0.0.5"),
        ("ssh admin\u{200b}:hunter2@10.0.0.5", "ssh [redacted]@10.0.0.5"),
        ("admin:hunter2@10\u{200b}.0.0.5", "[redacted]@10\u{200b}.0.0.5"),
        (
            "admin:hunter2@db.ex\u{430}mple.com",
            "[redacted]@db.ex\u{430}mple.com",
        ),
        ("admin:hunter2\u{ff20}10.0.0.5", "[redacted]\u{ff20}10.0.0.5"),
        ("admin\u{ff1a}hunter2@10.0.0.5", "[redacted]@10.0.0.5"),
        (
            "admin:hunter2@\u{ff11}\u{ff10}.0.0.5",
            "[redacted]@\u{ff11}\u{ff10}.0.0.5",
        ),
        ("\u{200d}admin:hunter2@10.0.0.5", "\u{200d}[redacted]@10.0.0.5"),
    ];
    for (text, expected) in cases {
        assert_eq!(scrubbed(text), expected, "{text}");
    }
}

#[test]
fn prose_in_other_scripts_around_a_ratio_or_a_mail_label_is_kept() {
    for text in [
        "caf\u{e9} 3:2@60fps",
        "\u{432}\u{440}\u{435}\u{43c}\u{44f} 10:30@home",
        "mailto:jos\u{e9}@example.com",
        "email\u{ff1a}bob@example.com",
        "na\u{ef}ve user@host.example",
        "\u{6771}\u{4eac} 16:9@1080p",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn an_address_after_every_mail_label_is_kept() {
    for label in [
        "author", "bcc", "cc", "contact", "email", "from", "im", "mail", "mailto", "reply-to", "sender",
        "sip", "sips", "tel", "to", "xmpp",
    ] {
        let text = format!("{label}:bob@example.com");
        assert_eq!(scrubbed(&text), text);
    }
}

#[test]
fn a_one_character_last_label_is_not_an_address() {
    assert_eq!(scrubbed("admin:pw@host.x"), "admin:pw@host.x");
}

#[test]
fn a_disguised_host_after_a_password_holding_an_at_sign_keeps_the_password_whole() {
    assert_eq!(
        scrubbed("ssh admin:p@ss.io@db.ex\u{430}mple.com"),
        "ssh [redacted]@db.ex\u{430}mple.com"
    );
}

#[test]
fn an_address_running_past_its_port_or_last_octet_is_not_an_address() {
    for text in ["admin:pw@cache:637901", "ssh admin:hunter2@10.0.0.5555"] {
        assert_eq!(scrubbed(text), text);
    }
}
