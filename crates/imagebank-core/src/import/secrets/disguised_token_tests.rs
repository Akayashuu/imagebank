use std::cell::Cell;

use super::character_memo::CharacterMemo;
use super::disguised_tokens::FOLD_CALLS;
use super::{Redaction, scrub_text};

const ZERO_WIDTHS: [char; 5] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}'];

fn scrubbed(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

#[test]
fn a_prefix_spelled_with_a_look_alike_letter_is_redacted() {
    let cases = [
        "use gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd now",
        "use \u{261}hp_Zq7LeakMark9RtYv9BnKx3Hd now",
        "use \u{455}k-Zq7LeakMark9RtYv9BnKx3Hd now",
        "use AK\u{399}AZQ7LEAKMARK9RTYV now",
        "use \u{ff47}\u{ff48}\u{ff50}_Zq7LeakMark9RtYv9BnKx3Hd now",
        "use n\u{440}m_Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc7F now",
    ];
    let leaking: Vec<(&str, String)> = cases
        .into_iter()
        .map(|text| (text, scrubbed(text)))
        .filter(|(_, clean)| clean != "use [redacted] now")
        .collect();
    assert!(leaking.is_empty(), "{leaking:?}");
}

#[test]
fn a_token_split_by_each_zero_width_character_is_redacted() {
    let leaking: Vec<(char, String)> = ZERO_WIDTHS
        .into_iter()
        .flat_map(|zero_width| {
            [
                format!("use gh{zero_width}p_Zq7LeakMark9RtYv9BnKx3Hd now"),
                format!("use sk-Zq7Le{zero_width}akMark9RtYv9BnKx3Hd now"),
                format!("use AKIA{zero_width}ZQ7LEAKMARK9RTYV now"),
                format!("use eyJhbGciOi{zero_width}J.eyJzdWIiOi.Zq7LeakMark9 now"),
                format!(
                    "use MTA5NzQ2NzM2NjU0NzgwODI2Nw.GhLm{zero_width}7q.Zq7LeakMark9RtYv9BnKx3HdQw4Ez5S now"
                ),
                format!("use 123456789:AA{zero_width}Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc now"),
            ]
            .map(|text| (zero_width, scrubbed(&text)))
        })
        .filter(|(_, clean)| clean != "use [redacted] now")
        .collect();
    assert!(leaking.is_empty(), "{leaking:?}");
}

#[test]
fn the_characters_around_a_disguised_token_are_kept_as_written() {
    assert_eq!(
        scrubbed(
            "\u{43a}\u{43e}\u{448}\u{43a}\u{430} gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd \u{6771}\u{4eac}, caf\u{e9}"
        ),
        "\u{43a}\u{43e}\u{448}\u{43a}\u{430} [redacted] \u{6771}\u{4eac}, caf\u{e9}"
    );
    assert_eq!(
        scrubbed("a\u{200b}b gh\u{200b}p_Zq7LeakMark9RtYv9BnKx3Hd\u{200b} \u{200b}end"),
        "a\u{200b}b [redacted]\u{200b} \u{200b}end"
    );
}

#[test]
fn prose_in_other_scripts_and_joined_emoji_is_kept() {
    for text in [
        "caf\u{e9} na\u{ef}ve Stra\u{df}e",
        "\u{41c}\u{43e}\u{441}\u{43a}\u{432}\u{430} \u{43d}\u{43e}\u{447}\u{44c}",
        "\u{395}\u{3bb}\u{3bb}\u{3ac}\u{3b4}\u{3b1}, \u{3b8}\u{3ac}\u{3bb}\u{3b1}\u{3c3}\u{3c3}\u{3b1}",
        "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
        "family \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        "e\u{301}toile \u{fb01}ne \u{ff46}\u{ff55}\u{ff4c}\u{ff4c}",
        "\u{441}\u{43a}-\u{43c}\u{43e}\u{441}\u{442}\u{43e}\u{432}\u{430}\u{44f} \u{43f}\u{43b}\u{430}\u{43d}",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_second_scrub_of_a_redacted_disguised_token_changes_nothing() {
    for text in [
        "\u{43a} gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd\u{200b}gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd",
        "sk-Zq7Le\u{200b}akMark9RtYv9BnKx3Hd [redacted]\u{200b}",
        "gh\u{200b}p_Zq7LeakMark9RtYv9BnKx3Hd ghp_Zq7LeakMark9RtYv9BnKx3Hd \u{455}k-Zq7LeakMark9RtYv",
    ] {
        let once = scrubbed(text);
        let mut findings = Redaction::default();
        assert_eq!(scrub_text(&once, &mut findings), once, "{text}");
        assert_eq!(findings.redacted, 0, "{text}");
    }
}

#[test]
fn each_distinct_character_is_folded_once_per_text() {
    let text = format!(
        "{} gh\u{440}_Zq7LeakMark9RtYv9BnKx3Hd",
        "\u{43a}\u{43e}\u{448}\u{43a}\u{430} ".repeat(20_000)
    );
    FOLD_CALLS.with(|calls| calls.set(0));
    scrub_text(&text, &mut Redaction::default());
    let calls = FOLD_CALLS.with(Cell::get);
    assert!(calls > 0, "no fold counted");
    assert!(calls <= 6 * super::MAX_REDACTION_PASSES, "{calls} folds");
}

#[test]
fn characters_sharing_a_memo_slot_each_keep_their_own_reading() {
    let mut memo = CharacterMemo::new();
    let computed = Cell::new(0_usize);
    let mut read = |character: char| {
        memo.reading(character, |character| {
            computed.set(computed.get().saturating_add(1));
            character
        })
    };
    let readings = ['\u{43a}', '\u{143a}', '\u{43a}', '\u{43a}'].map(&mut read);
    assert_eq!(readings, ['\u{43a}', '\u{143a}', '\u{43a}', '\u{43a}']);
    assert_eq!(computed.get(), 3);
}

#[test]
fn a_fullwidth_hyphen_or_full_stop_inside_a_token_is_read_as_ascii() {
    for text in [
        "use sk\u{ff0d}Zq7LeakMark9RtYv9BnKx3Hd now",
        "use glpat\u{ff0d}Zq7LeakMark9RtYv9BnKx now",
        "use xoxb\u{ff0d}Zq7LeakMark9RtYv9BnKx3Hd now",
    ] {
        assert_eq!(scrubbed(text), "use [redacted] now", "{text}");
    }
    assert_eq!(
        scrubbed("use eyJhbGciOiJ\u{ff0e}eyJzdWIiOi\u{ff0e}Zq7Leak\u{ff0d}Mark9 now"),
        "use [redacted] now"
    );
}

#[test]
fn a_prolonged_sound_mark_inside_a_token_is_read_as_a_hyphen() {
    for text in [
        "use sk\u{30fc}Zq7LeakMark9RtYv9BnKx3Hd now",
        "use sk\u{ff70}Zq7LeakMark9RtYv9BnKx3Hd now",
    ] {
        assert_eq!(scrubbed(text), "use [redacted] now", "{text}");
    }
    for text in [
        "\u{30b9}\u{30fc}\u{30d1}\u{30fc} sk\u{30fc}Zq7",
        "\u{30e9}\u{30fc}\u{30e1}\u{30f3} ghp\u{30fc}",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn each_look_alike_reading_keeps_a_token_whole() {
    for (reading, text) in [
        (
            "numeric class",
            "use 12345678\u{661}:AAZq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc now",
        ),
        ("marks dropped", "use gh\u{1e55}_Zq7LeakMark9RtYv9BnKx3Hd now"),
        ("identity", "use g\u{142}pat-Zq7LeakMark9RtYv9BnKx now"),
        (
            "several ASCII characters",
            "use ghp_Zq7Leak\u{e6}Mark9RtYv9BnKx3Hd now",
        ),
        ("only candidate", "use ghp_Zq7Leak\u{1e3f}ark9RtYv9BnKx3Hd now"),
    ] {
        assert_eq!(scrubbed(text), "use [redacted] now", "{reading}: {text}");
    }
}

#[test]
fn a_token_starting_inside_a_run_of_folded_characters_keeps_the_run_head() {
    assert_eq!(
        scrubbed(
            "\u{ff41}\u{3000}\u{ff47}\u{ff48}\u{ff50}\u{ff3f}Zq7LeakMark9RtYv9BnKx3Hd\u{ff4e}\u{3000}\u{ff4f}\u{ff57}"
        ),
        "\u{ff41}\u{3000}[redacted]\u{3000}\u{ff4f}\u{ff57}"
    );
}

#[test]
fn a_dash_look_alike_inside_a_token_is_read_as_ascii() {
    for disguise in [
        '\u{2014}', '\u{2015}', '\u{2500}', '\u{2501}', '\u{4e00}', '\u{2f00}', '\u{31d0}', '\u{1173}',
        '\u{3161}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}',
    ] {
        let text = format!("use sk{disguise}Zq7LeakMark9RtYv9BnKx3Hd now");
        assert_eq!(scrubbed(&text), "use [redacted] now", "{disguise:?}");
    }
    assert_eq!(
        scrubbed("use ghp\u{2017}Zq7LeakMark9RtYv9BnKx3Hd now"),
        "use [redacted] now"
    );
}

#[test]
fn a_token_found_as_written_inside_a_longer_disguised_one_is_redacted_from_the_disguised_start() {
    assert_eq!(
        scrubbed("use -\u{200d}ghp_Zq7-sk-LeakMark9RtYv9BnKx now"),
        "use -\u{200d}[redacted] now"
    );
}

#[test]
fn a_halfwidth_voiced_mark_inside_a_token_is_skipped() {
    for text in [
        "use ghp_Zq7\u{ff9e}LeakMark9RtYv9BnKx3Hd2Wp now",
        "use AKIA\u{ff9f}ZQ7LEAKMARK9RTYV now",
    ] {
        assert_eq!(scrubbed(text), "use [redacted] now", "{text}");
    }
}

#[test]
fn a_run_of_readings_of_different_widths_maps_back_to_whole_characters() {
    for (text, expected) in [
        (
            "use ghp_Zq7Leak\u{ff41}\u{fb01}Mark9RtYv9 now",
            "use [redacted] now",
        ),
        (
            "use ghp_Zq7Leak\u{fb01}\u{ff41}Mark9RtYv9 now",
            "use [redacted] now",
        ),
        (
            "\u{ff41}\u{fb01} use ghp_Zq7LeakMark9RtYv9 now",
            "\u{ff41}\u{fb01} use [redacted] now",
        ),
        (
            "use ghp_Zq7Leak\u{ff41}\u{1d400}Mark9RtYv9 now",
            "use [redacted] now",
        ),
        (
            "use ghp_Zq7Leak\u{1d400}\u{ff41}Mark9RtYv9 now",
            "use [redacted] now",
        ),
        (
            "\u{ff41}\u{1d400} use ghp_Zq7LeakMark9RtYv9 now",
            "\u{ff41}\u{1d400} use [redacted] now",
        ),
    ] {
        assert_eq!(scrubbed(text), expected, "{text}");
    }
}

#[test]
fn a_token_ending_inside_a_reading_takes_the_whole_character() {
    assert_eq!(
        scrubbed("use ghp_Zq7LeakMark9RtYv9\u{2488} now"),
        "use [redacted] now"
    );
    assert_eq!(
        scrubbed("use ghp_Zq7LeakMark9RtYv9\u{2488}\u{2488} now"),
        "use [redacted]\u{2488} now"
    );
}

#[test]
fn a_character_whose_skeleton_mixes_a_prolonged_sound_mark_with_other_pieces_is_not_a_hyphen() {
    for character in ['\u{adf8}', '\u{4eca}', '\u{3220}'] {
        let text = format!("use ghp_Zq7LeakMark9{character}RtYv now");
        assert_eq!(scrubbed(&text), format!("use [redacted]{character}RtYv now"));
    }
}
