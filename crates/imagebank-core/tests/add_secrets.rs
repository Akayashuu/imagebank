//! An add keeps no generation secret: a secret-named key and a token-shaped value leave no trace.

use imagebank_core::{AnnotationChange, Generation, NewEntry, Origin};
use std::sync::Arc;

use serde_json::{Map, json};

mod support;

use support::{bank, owner, png, slug};

const SECRET_KEY_VALUE: &str = "sk-LEAKKEY123456789";
const TOKEN_VALUE: &str = "sk-LEAKTOKEN123456789";

#[cfg(test)]
fn leaky_entry(name: &str) -> NewEntry {
    let mut options = Map::new();
    options.insert("api_key".to_owned(), json!(SECRET_KEY_VALUE));
    options.insert("steps".to_owned(), json!(20));
    options.insert("style".to_owned(), json!(TOKEN_VALUE));
    NewEntry {
        project: slug("enderbot"),
        collection: slug("pets"),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: Some(Generation {
            prompt: Some(format!("a fox, token {TOKEN_VALUE}")),
            options: Arc::new(options),
            ..Generation::by(slug("pixellab"))
        }),
        annotation: AnnotationChange::default(),
    }
}

#[test]
fn a_secret_key_and_a_token_value_never_reach_the_bank() {
    let (_directory, bank) = bank();
    let entry = leaky_entry("fox");
    let added = bank.add(png(8, 8, 1), &entry, &owner()).unwrap();
    let stored = serde_json::to_string(&bank.get(added.id).unwrap()).unwrap();
    assert!(!stored.contains("api_key"), "{stored}");
    assert!(!stored.contains("LEAK"), "{stored}");
    assert!(stored.contains("steps"), "{stored}");
}

#[test]
fn the_add_report_counts_the_drops_and_redactions_without_their_values() {
    let (_directory, bank) = bank();
    let entry = leaky_entry("fox");
    let added = bank.add_reporting(png(8, 8, 2), &entry, &owner()).unwrap();
    assert_eq!(added.redaction.dropped, 1);
    assert_eq!(added.redaction.redacted, 2);
    let reported = serde_json::to_string(&added).unwrap();
    assert!(!reported.contains("LEAK"), "{reported}");
    assert!(!reported.contains("api_key"), "{reported}");
}

#[test]
fn the_store_scrubs_the_generation_prompt_it_is_given() {
    let (_directory, bank) = bank();
    let mut entry = leaky_entry("fox");
    entry.generation = Some(Generation {
        prompt: Some(format!("a fox {TOKEN_VALUE} at dusk")),
        ..Generation::by(slug("pixellab"))
    });
    let added = bank.add(png(8, 8, 3), &entry, &owner()).unwrap();
    let stored = serde_json::to_value(bank.get(added.id).unwrap()).unwrap();
    assert_eq!(
        stored["generation"]["prompt"], "a fox [redacted] at dusk",
        "{stored}"
    );
}
