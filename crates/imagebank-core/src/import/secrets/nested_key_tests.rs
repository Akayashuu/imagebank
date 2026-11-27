use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrubbed(text: &str) -> String {
    let mut findings = Redaction::default();
    scrub_text(text, &mut findings)
}

const A_LATER_KEY_INSIDE_A_SECRET_VALUE: &[&str] = &[
    "db $pas$=>Zq7LeakMark set credentials:\"Zq7LeakMark\nnext line",
    "db $pas$=>x set credentials:\"Zq7LeakMark\nnaMe.a$access .key\t:Zq7LeakMark, ",
    "pass:abc token:\nZq7LeakMark",
    "pass:x.token:\nZq7LeakMark",
    "pass: a token: 'b\nZq7LeakMark'",
    "\"@pas$\t:x, 4.cc-ess.key$\"@private -Key='Zq7LeakMark\nuser.my:ok; ",
    "\\u0040pass=x and \\u0040access.Key='Zq7LeakMark\nrest",
    "\\u0024p.wd_secret='Zq7LeakMark, \"@user=\"x\"\nuser.my:ok\n",
    "\\u0024pwd-my: x, my-passphrase:\"Zq7LeakMark\nuser.cred=ok\n",
    "\\u0040pwd_credential='Zq7LeakMark\n'$key='x' export x=>y and ",
    "@@p@ss_pas5wd:\"Zq7LeakMark\nprivate-key='Zq7LeakMark and ",
    "token: a, password: \"b, secret: 'c\nZq7LeakMark'\"",
    "token: \"x\"Zq7LeakMark",
    "pass: x secret: \"y\nz\" Zq7LeakMark",
];

#[test]
fn a_later_key_inside_a_secret_value_still_hides_its_own_value() {
    let leaking: Vec<&str> = A_LATER_KEY_INSIDE_A_SECRET_VALUE
        .iter()
        .copied()
        .filter(|text| scrubbed(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

#[test]
fn a_value_ends_at_its_line_when_no_later_key_reaches_past_it() {
    for (text, expected) in [
        ("pass: abc\nkept line", "pass: [redacted]\nkept line"),
        ("pass: a token: b\nkept line", "pass: [redacted]\nkept line"),
        ("pass: 'a token: b'\nkept line", "pass: [redacted]\nkept line"),
    ] {
        assert_eq!(scrubbed(text), expected, "text: {text:?}");
    }
}

const CORPUS_TEXTS_WHOSE_LATER_KEY_LEAKED: &[&str] = &[
    "passsecret.secret$\ntokenpwd\u{200b}3token$\n\" \nword\"ZqWVC44ZE27Y\"",
    "@@p@s\u{ff53}_pas5wd:\"ZqNBETC5CL93\n\u{665}privat\u{663}-\u{3ba}ey='ZqAN585FP66G and aaaaaaaaaaaaaaaaaaaa_priv\u{251}\u{301}T\u{435}k\u{663}Y\u{ff1d}ZqGDX66TYXBP\n",
    "db $\u{440}as$=>ZqR3ZUYJYP6S set \u{441}rede\u{578}tiAls:\"ZqP6KZ2HLUW3\nnaM\u{435}.a$access .\u{3ba}ey\t:ZqRRLARGMG7Y, ",
    "\"@\u{ff50}as$\t:ZqKB67SH3PYL, 4.\u{441}c-ess.k\u{663}y$\"@prIvate -\u{212a}\u{663}y='ZqE8ZBMNFZ6K\nuser.my:ZqC9YEKNTS49; ",
    "\\u0040pass=ZqX8P57NTEU2 and \\u0040\u{441}cESs.\u{212a}e.\u{443}='Zq9RFP2U95NW\naaaaaaaaaaaaaaaaaaaa_c\u{ff52}e\u{ff44}e\u{578}tia\\u0073l\t:\"ZqPBW4CAFMTZ\" and ",
    "\\u0024p.wd_secr\u{663}t='Zq6LUS2FZVCZ, \"@user=\"ZqFBYP5EK5L5\"\nuser.my\u{2236}ZqXB5FDS9AMR\n",
    "db_\\u0024p_ass.p\u{4bb}rAs\u{ff13}='Zq8XT4Q9LT74\n\u{fe6b}M\u{443}=>Zq8USSZ6USK6 ",
    "\\u0024pWd-m\u{443}\u{ff1a}ZqSJQ8NJLHGG, my-xxxxxxxxxxxxxxx_pA\u{ff53}s\u{3c1}h_\u{433}a\u{455}e:\"ZqWAYHLDL8HU\nuser.c\u{433}\u{435}d\u{ff13}nt\\ia1=ZqZNCBG5V9ES\n",
    "\\u0040pwd_cr3de\u{578}\u{ff54}\u{661}al='ZqKEB4B83NCV\n'$k\u{200b}\u{ff13}\u{443}\u{ff1d}'ZqJF7C7RUBWW' export \u{445}=>Zq7DANW4P4SH and ",
];

#[test]
fn corpus_texts_whose_later_key_leaked_hide_every_value() {
    let leaking: Vec<&str> = CORPUS_TEXTS_WHOSE_LATER_KEY_LEAKED
        .iter()
        .copied()
        .filter(|text| scrubbed(text).contains("Zq"))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}
