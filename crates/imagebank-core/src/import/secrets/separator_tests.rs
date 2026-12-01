use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
use icu_properties::{CodePointMapData, CodePointSetData};
use serde_json::{Map, json};
use unicode_normalization::UnicodeNormalization;

use super::keyed_fold::pieces::decimal_value;
use super::{Redaction, strip_object};
use crate::confusables::skeleton_of;

const MARKER: &str = "Zq7LeakMark";

fn scrubbed(text: &str) -> String {
    let mut object = Map::new();
    object.insert("description".to_owned(), json!(text));
    let mut findings = Redaction::default();
    strip_object(&mut object, &mut findings);
    object["description"].as_str().unwrap_or_default().to_owned()
}

fn code_points_where(predicate: impl Fn(char) -> bool) -> Vec<char> {
    (0..=0x0010_FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|character| predicate(*character))
        .collect()
}

fn code_points_of_category(category: GeneralCategory) -> Vec<char> {
    let categories = CodePointMapData::<GeneralCategory>::new();
    code_points_where(|character| categories.get(character) == category)
}

#[test]
fn every_spacing_mark_after_a_secret_key_is_a_separator() {
    for mark in code_points_of_category(GeneralCategory::SpacingMark) {
        let text = format!("password{mark}: {MARKER}, next");
        assert!(
            !scrubbed(&text).contains(MARKER),
            "U+{:04X} leaks as a key tail: {text:?}",
            u32::from(mark)
        );
    }
}

#[test]
fn the_colon_and_equals_look_alikes_with_an_alphabetic_name_separate_a_secret_key() {
    let look_alikes = [
        '\u{2d0}',
        '\u{903}',
        '\u{a83}',
        '\u{a4fd}',
        '\u{a60c}',
        '\u{1015b}',
        '\u{11002}',
        '\u{11053}',
        '\u{11082}',
        '\u{11182}',
        '\u{115be}',
        '\u{116ac}',
        '\u{11838}',
        '\u{11dd9}',
    ];
    for look_alike in look_alikes {
        let text = format!("password{look_alike}{MARKER}, next");
        assert!(
            !scrubbed(&text).contains(MARKER),
            "U+{:04X} leaks as a key tail: {text:?}",
            u32::from(look_alike)
        );
    }
}

#[test]
fn every_default_ignorable_code_point_inside_a_secret_key_is_ignored() {
    let default_ignorables = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let variation_selectors = ['\u{fe0f}', '\u{e0100}'];
    for filler in code_points_where(|character| default_ignorables.contains(character))
        .into_iter()
        .chain(variation_selectors)
    {
        for text in [
            format!("pa{filler}ss{filler}word: {MARKER}"),
            format!("password{filler}: {MARKER}"),
        ] {
            assert!(
                !scrubbed(&text).contains(MARKER),
                "U+{:04X} leaks inside a key: {text:?}",
                u32::from(filler)
            );
        }
    }
}

#[test]
fn every_symbol_whose_compatibility_form_is_alphanumeric_separates_a_secret_key() {
    let symbols = code_points_where(|character| {
        !character.is_alphanumeric() && character.nfkd().any(char::is_alphanumeric)
    });
    assert_eq!(symbols.len(), 902);
    for symbol in symbols {
        let text = format!("password{symbol}: {MARKER}");
        assert!(
            !scrubbed(&text).contains(MARKER),
            "U+{:04X} leaks as a key tail: {text:?}",
            u32::from(symbol)
        );
    }
}

#[test]
fn a_code_line_with_a_secret_word_before_its_equals_sign_is_accepted_over_redaction() {
    assert_eq!(scrubbed("let token = get_token();"), "let token = [redacted]");
}

#[test]
fn a_decimal_digit_glued_after_a_secret_word_names_a_key_like_its_ascii_form() {
    assert!(!scrubbed("pass\u{663}word: Zq7LeakMark").contains(MARKER));
    assert!(!scrubbed("pass3word: Zq7LeakMark").contains(MARKER));
}

#[test]
fn every_decimal_digit_inside_a_secret_word_is_redacted_when_its_value_or_its_look_alike_is() {
    for digit in code_points_of_category(GeneralCategory::DecimalNumber) {
        let value = decimal_value(digit)
            .and_then(|value| char::from_digit(value, 10))
            .unwrap_or(digit);
        let look_alike = skeleton_of(&digit.to_string());
        let keeps = |character: &str| scrubbed(&format!("passw{character}rd: {MARKER}")).contains(MARKER);
        assert_eq!(
            keeps(&digit.to_string()),
            keeps(&value.to_string()) && keeps(&look_alike),
            "U+{:04X} is not redacted exactly like its value and look-alike",
            u32::from(digit)
        );
    }
}

#[test]
fn the_halfwidth_voiced_sound_marks_separate_a_secret_key_through_their_compatibility_form() {
    for mark in ['\u{ff9e}', '\u{ff9f}'] {
        let text = format!("password{mark}{MARKER}, next");
        assert!(
            !scrubbed(&text).contains(MARKER),
            "U+{:04X} leaks as a key tail: {text:?}",
            u32::from(mark)
        );
    }
}

#[test]
fn every_non_alphanumeric_other_symbol_separates_a_secret_key_from_its_value() {
    for symbol in code_points_of_category(GeneralCategory::OtherSymbol) {
        if symbol.is_alphanumeric() {
            continue;
        }
        let text = format!("password{symbol}: {MARKER}, next");
        assert!(
            !scrubbed(&text).contains(MARKER),
            "U+{:04X} leaks as a key tail: {text:?}",
            u32::from(symbol)
        );
    }
}

#[test]
fn a_circled_letter_after_a_key_is_a_letter_like_its_ascii_form() {
    for text in [
        format!("passwordⓐ: {MARKER}, next"),
        format!("passworda: {MARKER}, next"),
    ] {
        assert!(
            scrubbed(&text).contains(MARKER),
            "{text:?} keeps its value as its ASCII form does"
        );
    }
}
