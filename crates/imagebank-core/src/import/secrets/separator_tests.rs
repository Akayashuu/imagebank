use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use serde_json::{Map, json};

use super::{Findings, strip_object};

const MARKER: &str = "Zq7LeakMark";

fn scrubbed(text: &str) -> String {
    let mut object = Map::new();
    object.insert("description".to_owned(), json!(text));
    let mut findings = Findings::default();
    strip_object(&mut object, &mut findings);
    object["description"].as_str().unwrap_or_default().to_owned()
}

fn code_points_of_category(category: GeneralCategory) -> Vec<char> {
    let categories = CodePointMapData::<GeneralCategory>::new();
    (0..=0x0010_FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|character| categories.get(*character) == category)
        .collect()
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
