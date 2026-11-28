use super::{Redaction, scrub_text};

const BODY: [&str; 3] = [
    "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7LeakLineOne",
    "MzEfYyjiQ1LeakLineTwo2xVb3Nh8kPq+Zr0Wm5Tg7Hy1Ud4Lc6Fe9Ja2Kb0Mn3",
    "NMoSfm76LeakLineThree8RtYv9BnKx3HdQw4Ez5Sx6Dc7Fv8Gb9Hn0Jm1Kl2Pq",
];

const KINDS: [&str; 8] = [
    "PRIVATE KEY",
    "RSA PRIVATE KEY",
    "EC PRIVATE KEY",
    "DSA PRIVATE KEY",
    "OPENSSH PRIVATE KEY",
    "ENCRYPTED PRIVATE KEY",
    "PGP PRIVATE KEY BLOCK",
    "SSH2 ENCRYPTED PRIVATE KEY",
];

fn scrubbed(text: &str) -> String {
    let mut findings = Redaction::default();
    scrub_text(text, &mut findings)
}

fn block(kind: &str, line_end: &str, indent: &str) -> String {
    let body: String = BODY.iter().flat_map(|line| [indent, line, line_end]).collect();
    format!("{indent}-----BEGIN {kind}-----{line_end}{body}{indent}-----END {kind}-----")
}

fn leaked_lines(clean: &str) -> Vec<&'static str> {
    BODY.into_iter()
        .filter(|line| clean.contains(&line.chars().skip(8).collect::<String>()))
        .collect()
}

#[test]
fn every_body_line_of_each_private_key_kind_is_redacted() {
    for kind in KINDS {
        let clean = scrubbed(&format!(
            "keep this\n{}\nnext line\nand this",
            block(kind, "\n", "")
        ));
        assert_eq!(leaked_lines(&clean), Vec::<&str>::new(), "{kind}: {clean}");
        assert!(clean.starts_with("keep this\n"), "{kind}: {clean}");
        assert!(clean.ends_with("\nand this"), "{kind}: {clean}");
    }
}

#[test]
fn a_pgp_block_with_armor_headers_is_redacted_whole() {
    let text = format!(
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: GnuPG v2\n\n{}\n=Zq7L\n-----END PGP PRIVATE KEY BLOCK-----",
        BODY.join("\n")
    );
    let clean = scrubbed(&text);
    assert_eq!(leaked_lines(&clean), Vec::<&str>::new(), "{clean}");
    assert!(!clean.contains("GnuPG"), "{clean}");
}

#[test]
fn crlf_indented_and_quoted_keys_are_redacted() {
    for kind in ["RSA PRIVATE KEY", "OPENSSH PRIVATE KEY"] {
        for text in [
            block(kind, "\r\n", ""),
            format!("key: |\n{}\nseed: 3", block(kind, "\n", "  ")),
            format!("\"{}\"", block(kind, "\n", "")),
            format!("'{}'", block(kind, "\r\n", "\t")),
        ] {
            let clean = scrubbed(&text);
            assert_eq!(
                leaked_lines(&clean),
                Vec::<&str>::new(),
                "{text:?} gave {clean:?}"
            );
        }
    }
}

#[test]
fn a_json_escaped_key_on_one_line_is_redacted() {
    let text = format!(
        "{{\"note\": \"{}\", \"seed\": 3}}",
        block("PRIVATE KEY", "\\n", "")
    );
    assert_eq!(scrubbed(&text), "{\"note\": \"[redacted]");
}

#[test]
fn a_key_without_its_end_line_is_redacted_to_the_end_of_the_text() {
    let text = format!(
        "before\n-----BEGIN RSA PRIVATE KEY-----\n{}\nafter the cut",
        BODY.join("\n")
    );
    assert_eq!(scrubbed(&text), "before\n[redacted]");
}

#[test]
fn a_header_without_its_closing_dashes_still_starts_the_redaction() {
    let text = format!("-----BEGIN RSA PRIVATE KEY\n{}", BODY.join("\n"));
    assert_eq!(scrubbed(&text), "[redacted]");
}

#[test]
fn a_lowercase_header_is_redacted_too() {
    let text = format!(
        "-----begin private key-----\n{}\n-----end private key-----",
        BODY.join("\n")
    );
    assert_eq!(scrubbed(&text), "[redacted]");
}

#[test]
fn prose_between_two_keys_is_kept() {
    let text = format!(
        "{} done\nthe middle stays\n{}",
        block("EC PRIVATE KEY", "\n", ""),
        block("PRIVATE KEY", "\n", "")
    );
    assert_eq!(scrubbed(&text), "[redacted]\nthe middle stays\n[redacted]");
}

#[test]
fn a_certificate_and_a_public_key_are_not_touched() {
    for kind in ["CERTIFICATE", "PUBLIC KEY", "PGP PUBLIC KEY BLOCK"] {
        let text = format!("{}\nprose", block(kind, "\n", ""));
        assert_eq!(scrubbed(&text), text, "{kind}");
    }
}

#[test]
fn text_after_the_end_marker_on_its_line_is_redacted_like_any_keyed_value() {
    let tail = format!("{}tail-on-the-end-line\nnext", block("RSA PRIVATE KEY", "\n", ""));
    assert_eq!(scrubbed(&tail), "[redacted]\nnext");
    let escaped = format!("{}}}eLKApYQ18/uS1KNusAcBLOCK", block("EC PRIVATE KEY", "\\n", ""));
    assert_eq!(scrubbed(&escaped), "[redacted]");
}

#[test]
fn a_quoted_value_opened_inside_a_key_block_is_redacted_through_its_closing_quote() {
    let text =
        "-----BEGIN PRIVATE KEY-----\ntoken: \"abc\n-----END PRIVATE KEY-----\nstill quoted\" end\nnext";
    assert_eq!(scrubbed(text), "[redacted]\nnext");
}

const PUTTY_KEY: &str = "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\nComment: eddsa-key\nPublic-Lines: 2\nAAAAC3NzaC1lZDI1NTE5AAAAIZq7LeakPublicOne\nZq7LeakPublicTwo9RtYv9BnKx3HdQw4Ez5Sx6Dc7\nPrivate-Lines: 1\nAAAAIZq7LeakPrivateLine8RtYv9BnKx3HdQw4Ez\nPrivate-MAC: 0a1b2c3d4e5f60718293a4b5c6d7e8f9";

#[test]
fn a_putty_key_file_is_redacted_through_its_mac_line() {
    let text = format!("my key\n{PUTTY_KEY}\nnext");
    assert_eq!(scrubbed(&text), "my key\n[redacted]\nnext");
    let escaped = format!("my key {}", PUTTY_KEY.replace('\n', "\\n"));
    assert_eq!(scrubbed(&escaped), "my key [redacted]");
}

#[test]
fn a_putty_key_cut_before_its_mac_line_is_redacted_to_the_end() {
    let cut = PUTTY_KEY.split("Private-MAC").next().unwrap_or_default();
    assert_eq!(scrubbed(&format!("key\n{cut}")), "key\n[redacted]");
}

#[test]
fn a_private_key_block_without_dashes_loses_every_body_line() {
    for kind in KINDS {
        for line_end in ["\n", "\r\n", "\\n"] {
            let body: String = BODY.iter().flat_map(|line| [line_end, line]).collect();
            let text = format!("note BEGIN {kind}{body}{line_end}END {kind}{line_end}after");
            let clean = scrubbed(&text);
            assert!(leaked_lines(&clean).is_empty(), "{kind}: {clean}");
            assert!(clean.starts_with("note [redacted]"), "{kind}: {clean}");
        }
    }
}

#[test]
fn a_dashless_block_with_armor_headers_loses_its_body() {
    let text = format!(
        "BEGIN RSA PRIVATE KEY\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0A1B\n\n{}\n{}",
        BODY[0], BODY[1]
    );
    let clean = scrubbed(&text);
    assert!(leaked_lines(&clean).is_empty(), "{clean}");
}

#[test]
fn prose_that_names_a_private_key_without_a_body_is_kept() {
    for text in [
        "begin the private key ceremony at dawn\nthe fox walks home",
        "BEGIN PRIVATE KEY art, neon green letters",
        "BEGIN PRIVATE KEY\nshort words here\nand more",
        "putty user key file poster",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn mixed_case_prose_about_a_private_key_keeps_the_text_after_it() {
    for text in [
        "Begin by making a private key\nthenrenderaneonfoxinthesnowwithgreenlightsandfog\nmore prompt text",
        "Begin with a private key\n3f786850e387550fdab836ed7e6dc881de23001b is the commit, then a fox",
        "begin private key\nthenrenderaneonfoxinthesnowwithgreenlightsandfog\nmore prompt text",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}
