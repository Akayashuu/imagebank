//! Entry names that mix Latin with another script are refused.

use imagebank_core::{EntryName, InvalidName};

#[test]
fn a_name_mixing_latin_with_another_script_is_refused() {
    for refused in [
        "p\u{0430}ypal",
        "pay\u{0440}al",
        "a\u{200d}\u{0431}",
        "\u{03b1}pple-a",
        "x\u{0391}",
    ] {
        let error = refused.parse::<EntryName>().unwrap_err();
        assert!(matches!(error, InvalidName::Character { .. }), "{refused:?}");
    }
}

#[test]
fn a_name_in_one_script_or_with_common_characters_is_kept() {
    for kept in [
        "\u{043f}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
        "\u{03b1}\u{03b2}-\u{03b3}",
        "casino 2 \u{1f600}",
        "h\u{00e9}ros-\u{00e9}t\u{00e9}",
        "paypal",
        "h\u{00e9}ros \u{732b}",
        "\u{732b}\u{306e}\u{76ee}",
        "\u{30ab}\u{30bf}\u{30ab}\u{30ca} Kana",
        "\u{d55c}\u{ae00} hangul",
    ] {
        kept.parse::<EntryName>().unwrap();
    }
}

#[test]
fn a_joiner_only_holds_inside_one_script() {
    "\u{0430}\u{200d}\u{0431}".parse::<EntryName>().unwrap();
    "a\u{200d}\u{0431}".parse::<EntryName>().unwrap_err();
}
