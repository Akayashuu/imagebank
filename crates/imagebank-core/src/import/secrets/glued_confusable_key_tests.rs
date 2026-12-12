use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const HANGUL_FIRST_SYLLABLE: u32 = 0xac00;
const SYLLABLES_PER_LEADING_JAMO: u32 = 588;
const IEUNG_INDEX: u32 = 11;

const GLUED_KEYS: [&str; 5] = [
    "password{}: {M}",
    "token{}={M}",
    "secret{}: {M}",
    "pwd{}: {M}",
    "password{}Value: {M}",
];

const PIECEWISE_O_LETTERS: [char; 14] = [
    '\u{0675}',
    '\u{16d69}',
    '\u{16d6a}',
    '\u{fc51}',
    '\u{fc52}',
    '\u{fc53}',
    '\u{fc54}',
    '\u{fcd7}',
    '\u{fcd8}',
    '\u{fd93}',
    '\u{fd94}',
    '\u{fdf2}',
    '\u{fdf3}',
    '\u{0140}',
];

const FOLDED_LETTER_FORMS: [char; 2] = ['\u{1e9a}', '\u{a4f2}'];

const SEPARATOR_LOOK_ALIKES: [char; 3] = ['\u{02cd}', '\u{30fc}', '\u{ff70}'];

fn ieung_syllables() -> impl Iterator<Item = char> {
    let first = HANGUL_FIRST_SYLLABLE + IEUNG_INDEX * SYLLABLES_PER_LEADING_JAMO;
    (first..first + SYLLABLES_PER_LEADING_JAMO).filter_map(char::from_u32)
}

fn leaking_after_glued(letters: impl Iterator<Item = char>) -> Vec<String> {
    letters
        .flat_map(|letter| {
            GLUED_KEYS.map(|template| template.replace("{}", &letter.to_string()).replace("{M}", MARKER))
        })
        .filter(|text| scrub(text).contains(MARKER))
        .collect()
}

#[test]
fn a_hangul_syllable_starting_with_ieung_glued_to_a_secret_word_names_a_key() {
    assert_eq!(leaking_after_glued(ieung_syllables()), Vec::<String>::new());
}

#[test]
fn a_character_whose_first_piece_folds_to_a_latin_letter_glued_to_a_secret_word_names_a_key() {
    assert_eq!(
        leaking_after_glued(PIECEWISE_O_LETTERS.into_iter()),
        Vec::<String>::new()
    );
}

#[test]
fn a_letter_form_read_as_the_letter_it_folds_to_glued_to_a_secret_word_names_a_key() {
    assert_eq!(
        leaking_after_glued(FOLDED_LETTER_FORMS.into_iter()),
        Vec::<String>::new()
    );
}

#[test]
fn a_plural_secret_word_before_a_separator_look_alike_names_a_key() {
    let leaking: Vec<String> = SEPARATOR_LOOK_ALIKES
        .into_iter()
        .flat_map(|look_alike| {
            [
                format!("passwords{look_alike}: {MARKER}"),
                format!("tokens{look_alike}={MARKER}"),
                format!("secrets{look_alike}: {MARKER}"),
            ]
        })
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_word_that_goes_on_in_latin_letters_after_a_secret_word_stays_plain() {
    for text in [
        "secretary: north",
        "tokenizer: north",
        "passport: 4",
        "secret\u{0430}ry: north",
        "tok\u{0435}nizer: north",
        "passp\u{043e}rt: 4",
        "secr\u{00e9}tary: north",
        "tok\u{00e9}nizer: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}
