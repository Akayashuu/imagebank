use super::{Redaction, scrub_text};

fn scrubbed(text: &str) -> String {
    let mut findings = Redaction::default();
    scrub_text(text, &mut findings)
}

#[test]
fn a_password_holding_a_slash_is_removed_with_its_user() {
    assert_eq!(
        scrubbed("see https://bob:hunter/22x@example.com/a now"),
        "see https://example.com/a now"
    );
}

#[test]
fn a_password_holding_an_at_sign_is_removed_up_to_the_last_one() {
    assert_eq!(
        scrubbed("https://bob:p@ss9word@example.com"),
        "https://example.com"
    );
    assert_eq!(scrubbed("ftp://u:a/b@c@d@host.net/x y"), "ftp://host.net/x y");
}

#[test]
fn each_url_of_a_line_loses_only_its_own_userinfo() {
    assert_eq!(
        scrubbed("https://a:x/y@one.dev and https://b:p@q@two.dev"),
        "https://one.dev and https://two.dev"
    );
}

#[test]
fn a_user_without_a_password_is_still_removed() {
    assert_eq!(scrubbed("https://deploy@host.dev/x"), "https://host.dev/x");
}

#[test]
fn urls_without_userinfo_are_kept() {
    for text in [
        "https://medium.com/@painter/red-fox",
        "http://localhost:8080/gallery",
        "https://example.com/a?b=c:d",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_port_then_an_at_sign_in_the_path_is_read_as_userinfo_as_documented() {
    assert_eq!(scrubbed("http://localhost:8080/@scope/pkg"), "http://scope/pkg");
}

#[test]
fn a_secret_word_inside_the_removed_password_still_redacts_its_value() {
    assert_eq!(
        scrubbed("https://bob:a/token=@host/path rest of line\nnext"),
        "https://[redacted]\nnext"
    );
}

#[test]
fn an_at_sign_after_a_query_or_fragment_is_not_read_as_userinfo() {
    for text in [
        "http://h:8080/?to=a@b.example",
        "http://[2001:db8::1]:8443/?mail=a@b.example",
        "https://host.example:8080/path?to=a@b.example",
        "https://host.example:8080/path#a@b.example",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_password_ends_at_the_first_query_or_fragment_mark() {
    assert_eq!(
        scrubbed("https://bob:hunter/22x@example.com/a?to=c@d.example"),
        "https://example.com/a?to=c@d.example"
    );
}

#[test]
fn a_disguised_scheme_separator_does_not_hide_a_password() {
    let cases = [
        (
            "https\u{200b}://admin:hunter2@db.example.com/x",
            "https\u{200b}://[redacted]@db.example.com/x",
        ),
        (
            "https\u{200d}://admin:hunter2@db.example.com/x",
            "https\u{200d}://[redacted]@db.example.com/x",
        ),
        (
            "https\u{ad}://admin:hunter2@10.0.0.5/x",
            "https\u{ad}://[redacted]@10.0.0.5/x",
        ),
        (
            "postgres\u{200b}://admin:hunter2@db.internal:5432/app",
            "postgres\u{200b}://[redacted]@db.internal:5432/app",
        ),
        (
            "https\u{ff1a}//admin:hunter2@db.example.com/x",
            "https\u{ff1a}//[redacted]@db.example.com/x",
        ),
        (
            "postgres\u{ff1a}//admin:hunter2@db.internal:5432/app",
            "postgres\u{ff1a}//[redacted]@db.internal:5432/app",
        ),
        (
            "https\u{200b}://bob:p@ss9word@example.com",
            "https\u{200b}://[redacted]@example.com",
        ),
        (
            "https\u{200b}://deploy@host.dev/x",
            "https\u{200b}://[redacted]@host.dev/x",
        ),
    ];
    for (text, expected) in cases {
        let once = scrubbed(text);
        assert_eq!(once, expected, "{text}");
        assert_eq!(scrubbed(&once), once, "{text}");
    }
}

#[test]
fn a_disguised_cookie_value_keeps_its_label() {
    assert_eq!(scrubbed("cookie: s\u{200b}id=abc"), "cookie: [redacted]");
}

#[test]
fn a_disguised_url_keeps_its_path_query_and_fragment_out_of_the_userinfo() {
    for (text, expected) in [
        (
            "https\u{ff1a}//u:p@h.io/x?y=a@b",
            "https\u{ff1a}//[redacted]@h.io/x?y=a@b",
        ),
        (
            "https\u{ff1a}//u@h.io/x#a@b",
            "https\u{ff1a}//[redacted]@h.io/x#a@b",
        ),
        ("https\u{ff1a}//h.io/p@x", "https\u{ff1a}//h.io/p@x"),
    ] {
        assert_eq!(scrubbed(text), expected, "{text}");
    }
}
