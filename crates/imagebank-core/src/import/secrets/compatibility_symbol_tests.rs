use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn leaks(key: &str) -> bool {
    let mut findings = Redaction::default();
    scrub_text(&format!("{key}: {MARKER}, next"), &mut findings).contains(MARKER)
}

const COMPATIBILITY_SYMBOL_KEYS: &[&str] = &[
    "p\u{ff20}ssword",
    "pa\u{ff04}\u{ff04}word",
    "\u{ff04}ecret",
    "p\u{fe6b}ss",
    "api\u{ff3f}key",
    "pa\u{fe69}\u{fe69}word",
    "user\u{ff3f}pass",
    "db\u{ff0d}pwd",
    "my\u{fe52}pass",
    "p\\uff20ssword",
    "api\\uff3fkey",
    "user\\uff3fpass",
];

#[test]
fn a_compatibility_form_of_a_key_symbol_inside_a_secret_name_does_not_hide_it() {
    let leaking: Vec<&str> = COMPATIBILITY_SYMBOL_KEYS
        .iter()
        .copied()
        .filter(|key| leaks(key))
        .collect();
    assert_eq!(leaking, Vec::<&str>::new());
}

const ASCII_FORMS: &[(char, &[char])] = &[
    ('$', &['\u{ff04}', '\u{fe69}']),
    ('@', &['\u{ff20}', '\u{fe6b}']),
    ('_', &['\u{ff3f}']),
    ('-', &['\u{ff0d}', '\u{fe63}']),
    ('.', &['\u{ff0e}', '\u{fe52}']),
];

const ASCII_KEYS: &[&str] = &[
    "p@ssword",
    "pa$$word",
    "$ecret",
    "p@ss",
    "tok@n",
    "api_key",
    "user_pass",
    "db-pwd",
    "my.pass",
    "price$5",
    "mail@home",
    "file_name",
    "re-run",
    "v1.2",
    "a$p",
    "@pwd",
    "x@y.pass",
    "us$er",
];

#[test]
fn a_compatibility_form_of_a_key_symbol_reads_exactly_like_the_ascii_symbol() {
    let differing: Vec<String> = ASCII_KEYS
        .iter()
        .flat_map(|key| {
            ASCII_FORMS.iter().flat_map(move |(ascii, forms)| {
                forms
                    .iter()
                    .filter(move |_| key.contains(*ascii))
                    .map(move |form| (*key, key.replace(*ascii, &form.to_string())))
            })
        })
        .filter(|(key, compatible)| leaks(key) != leaks(compatible))
        .map(|(_, compatible)| compatible)
        .collect();
    assert_eq!(differing, Vec::<String>::new());
}
