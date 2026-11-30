use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const LETTERS_OF_OTHER_SCRIPTS: [&str; 10] = [
    "\u{5c71}\u{9053}",
    "\u{30d1}\u{30b9}\u{30ef}\u{30fc}\u{30c9}",
    "\u{3042}\u{308a}",
    "\u{be44}\u{bc00}",
    "\u{043a}\u{043b}\u{044e}\u{0447}",
    "\u{03ba}\u{03bb}\u{03b5}\u{03b9}\u{03b4}\u{03af}",
    "\u{0645}\u{0641}\u{062a}\u{0627}\u{062d}",
    "\u{05de}\u{05e4}\u{05ea}\u{05d7}",
    "\u{0e23}\u{0e2b}\u{0e31}\u{0e2a}",
    "\u{0915}\u{0941}\u{0902}\u{091c}\u{0940}",
];

const SECRET_WORDS_AND_SEPARATORS: [&str; 6] = [
    "pass\u{ff0c}",
    "pass: ",
    "pwd=",
    "password: ",
    "PASS\u{3001}",
    "pass\u{2014}",
];

#[test]
fn a_secret_word_glued_after_a_letter_of_another_script_names_a_key() {
    let leaking: Vec<String> = LETTERS_OF_OTHER_SCRIPTS
        .iter()
        .flat_map(|letters| SECRET_WORDS_AND_SEPARATORS.map(|word| format!("{letters}{word}{MARKER}")))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_pass_word_spelled_with_look_alikes_after_another_script_still_names_a_key() {
    for text in [
        format!("my_p\u{0430}ss: {MARKER}"),
        format!("\u{5c71}p\u{0430}ss: {MARKER}"),
        format!("\u{5c71}\u{ff50}\u{ff41}\u{ff53}\u{ff53}: {MARKER}"),
    ] {
        assert!(!scrub(&text).contains(MARKER), "{text:?}");
    }
}

#[test]
fn a_pass_word_glued_after_a_latin_letter_is_still_not_a_key() {
    for text in [
        "bypass: the lock is open",
        "compass: north",
        "passage: the gold key",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_word_that_goes_on_after_pass_does_not_name_a_key_after_another_script() {
    for text in [
        "\u{5c71}\u{9053}passage: the gold key",
        "\u{5c71}\u{9053}passport: blue",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_word_ending_in_pass_after_another_script_names_a_key_by_design() {
    assert_eq!(
        scrub("\u{5c71}\u{9053}compass: north"),
        "\u{5c71}\u{9053}compass: [redacted]"
    );
}
