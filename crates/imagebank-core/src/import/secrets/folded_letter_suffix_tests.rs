use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const NON_LATIN_SUFFIX_KEYS: [&str; 20] = [
    "password\u{a78c}, {}",
    "password\u{a78c}: {}",
    "password\u{a78c} {}",
    "\u{a78c}password\u{a78c}: \u{a78c}{}\u{a78c}",
    "password\u{2cb3}, {}",
    "password\u{2cc7}{}",
    "password\u{0431}: {}",
    "token\u{0431}: {}",
    "pa\u{0586}\u{0586}word: {}",
    "pa\u{0586}\u{0586}Value: {}",
    "password\u{03b8}: {}",
    "password\u{03b8}Value: {}",
    "password\u{02a6}: {}",
    "password\u{00f0}: {}",
    "password\u{044a}: {}",
    "password\u{1d5d}: {}",
    "password\u{1dbf}: {}",
    "secret\u{0431}x=\"{}\"",
    "PASSWORD\u{03b8}: {}",
    "secre\u{3112}\u{4ee4}: {}",
];

#[test]
fn a_letter_that_does_not_fold_to_a_lowercase_latin_letter_after_a_secret_word_names_a_key() {
    let leaking: Vec<String> = NON_LATIN_SUFFIX_KEYS
        .iter()
        .map(|template| template.replace("{}", MARKER))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_letter_that_folds_to_a_lowercase_latin_letter_continues_a_plain_word() {
    for text in [
        "secret\u{0430}ry: north",
        "tok\u{0435}nizer: north",
        "passp\u{043e}rt: 4",
        "secretary: north",
        "SECRETARY: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_small_modifier_letter_continues_a_plain_word_like_the_letter_it_folds_to() {
    let older = ['\u{00aa}', '\u{2090}', '\u{2093}'];
    let added_by_unicode_18 = [
        '\u{058c}'..='\u{058c}',
        '\u{209d}'..='\u{209f}',
        '\u{1df2d}'..='\u{1df2d}',
        '\u{1df31}'..='\u{1df32}',
        '\u{1df34}'..='\u{1df34}',
        '\u{1df37}'..='\u{1df37}',
        '\u{1df39}'..='\u{1df39}',
        '\u{1df3f}'..='\u{1df3f}',
        '\u{1df41}'..='\u{1df41}',
        '\u{1df45}'..='\u{1df47}',
        '\u{1df49}'..='\u{1df49}',
        '\u{1df4e}'..='\u{1df4f}',
        '\u{1df52}'..='\u{1df52}',
        '\u{1df55}'..='\u{1df55}',
        '\u{1df5a}'..='\u{1df5a}',
        '\u{1df7d}'..='\u{1df7d}',
        '\u{1dfd0}'..='\u{1dfd0}',
        '\u{1dfd2}'..='\u{1dfd6}',
        '\u{1dfd9}'..='\u{1dfd9}',
        '\u{1dfdb}'..='\u{1dfdd}',
        '\u{1dffb}'..='\u{1dffe}',
    ]
    .into_iter()
    .flatten();
    for letter in older.into_iter().chain(added_by_unicode_18) {
        let text = format!("password{letter}: north");
        assert_eq!(scrub(&text), text, "U+{:04X} names a key", u32::from(letter));
    }
}
