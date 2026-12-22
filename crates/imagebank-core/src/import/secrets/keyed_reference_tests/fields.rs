use std::sync::LazyLock;

use super::{PASS_WORDS, SECRET_WORDS, covers, keyed_spans, reference_spans};
use crate::confusables::skeleton_of;
use crate::import::secrets::keyed::FIELD_WORDS;

const FIELD_KEY_TEXTS: &[&str] = &[
    "tokensfile: hunter",
    "TOKENKEYVALUE: hunter",
    "passwordfilename: hunter",
    "TOKENNAME: hunter",
    "pwdshash=hunter",
    "PASSESFILENAME=hunter",
];

static FIELD_SPELLINGS: LazyLock<Vec<String>> = LazyLock::new(|| {
    FIELD_WORDS
        .iter()
        .flat_map(|field| [(*field).to_owned(), skeleton_of(field)])
        .collect()
});

pub(super) fn reference_ends_on_a_field(joined: &str, last_word: &str) -> bool {
    let one_field = without_a_field(joined, last_word);
    let two_fields: Vec<(String, String)> = one_field
        .iter()
        .flat_map(|(before, glued)| without_a_field(before, glued))
        .collect();
    one_field.iter().chain(&two_fields).any(|(before, glued)| {
        names(glued).any(|name| PASS_WORDS.contains(&name))
            || glued_names(before, glued).any(|name| SECRET_WORDS.iter().any(|word| name.ends_with(word)))
    })
}

fn without_a_field(joined: &str, last_word: &str) -> Vec<(String, String)> {
    FIELD_SPELLINGS
        .iter()
        .filter_map(|field| {
            Some((
                joined.strip_suffix(field)?.to_owned(),
                last_word.strip_suffix(field)?.to_owned(),
            ))
        })
        .collect()
}

const PLURALS: [&str; 3] = ["", "s", "es"];

fn names(glued: &str) -> impl Iterator<Item = &str> {
    PLURALS
        .into_iter()
        .filter_map(|plural| glued.strip_suffix(plural))
}

fn glued_names<'text>(before: &'text str, glued: &'text str) -> impl Iterator<Item = &'text str> {
    PLURALS.into_iter().filter_map(|plural| {
        glued
            .strip_suffix(plural)
            .filter(|name| !name.is_empty())
            .and_then(|_| before.strip_suffix(plural))
    })
}

#[test]
fn the_scanner_and_the_reference_read_the_fields_of_a_secret_as_a_key() {
    for text in FIELD_KEY_TEXTS {
        let spans = reference_spans(text);
        assert!(
            !spans.is_empty() && covers(&keyed_spans(text), &spans),
            "{text:?}"
        );
    }
}
