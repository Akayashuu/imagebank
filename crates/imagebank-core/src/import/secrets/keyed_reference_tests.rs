use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::keyed::{
    FIELD_WORDS, LineBreaks, ORDINARY_PASS_WORDS, PASS_WORDS, SECRET_WORDS, cover, hex_character,
    is_ignorable, is_key_character, is_name_separator, is_separator, keyed_spans, value_after,
};
use super::keyed_fold::pieces::{decimal_value, unmarked_skeleton};
use crate::confusables::skeleton_of;

mod glued;

const TOKENS: &[&str] = &[
    "pass", "passw", "rd", "word", "pwd", "secret", "token", "password", "_", "-", ".", " ", "\"", "'", ":",
    "=", "\\u0070", "\\u00", "\\", "u", "\\u", "\u{200b}", "\u{301}", "\u{665}", "\u{130}", "ß", "ｐ", "a",
    "1", "\n", ",", "\u{ff9e}", "\\u200b", "\\u0301", "\\uD800", "\\u0020", "é", "$", "@", "\\u0024",
    "\\u0040", "\\u005f", "\u{ff04}", "\u{ff20}", "\u{ff3f}", "\u{fe6b}", "\u{ff0e}", "\\uff04", "\\uff20",
    "!", ")", " - ", "\u{2014}", "\u{3001}", "\u{ff0c}", "hunter", "(", "\u{5c71}", "\u{043a}", "\u{be44}",
    "\u{0430}", "\u{02bc}", "\u{02ee}", "\u{0640}", "s", "es", "2", "Key", "Value", "S", "db", "com", "by",
    "e", "\u{3005}", "\u{309d}", "PASSWORD", "TOKEN", "Id", "\u{ff53}", "\u{0455}", "\u{00b2}", "\u{0111}",
    "\u{0282}", "\u{0e46}", "pa$$", "P@$$", "\u{2474}", "\u{33b1}", "\u{2122}", "\u{0140}", "\u{a4d3}",
    "\u{20ae}", "\u{0431}", "\u{03b8}", "\u{a78c}", "\u{0586}", "\u{3112}", "\u{c544}", "\u{0675}",
    "\u{fc51}", "\u{1e9a}", "\u{a4f2}", "\u{02cd}", "\u{30fc}", "\u{ff70}", "\u{0410}", "\u{ff21}",
    "\u{2160}", "\u{2100}", "HASH", "ID", "KEY", "hash", "api",
];

const REFERENCE_DASHES: [char; 22] = [
    '\u{02d7}',
    '\u{05be}',
    '\u{06d4}',
    '\u{1806}',
    '\u{1bf3}',
    '\u{2010}',
    '\u{2011}',
    '\u{2012}',
    '\u{2013}',
    '\u{2014}',
    '\u{2015}',
    '\u{2043}',
    '\u{2212}',
    '\u{2796}',
    '\u{2e17}',
    '\u{2e3a}',
    '\u{2e3b}',
    '\u{301c}',
    '\u{30fc}',
    '\u{fe31}',
    '\u{fe58}',
    '\u{10191}',
];

const REFERENCE_DOTS: [char; 11] = [
    '\u{00b7}',
    '\u{0589}',
    '\u{0701}',
    '\u{0702}',
    '\u{2027}',
    '\u{3002}',
    '\u{a60e}',
    '\u{abec}',
    '\u{ff61}',
    '\u{10a50}',
    '\u{1d16d}',
];

const REFERENCE_UNDERSCORES: [char; 2] = ['\u{02cd}', '\u{2017}'];

fn reference_look_alike(character: char) -> char {
    if REFERENCE_DASHES.contains(&character) {
        '-'
    } else if REFERENCE_DOTS.contains(&character) {
        '.'
    } else if REFERENCE_UNDERSCORES.contains(&character) {
        '_'
    } else {
        character
    }
}

fn reference_key_symbol(character: char) -> char {
    if character.is_ascii() {
        return character;
    }
    let look_alike = reference_look_alike(character);
    if look_alike != character {
        return look_alike;
    }
    let pieces: Vec<char> = character
        .nfkd()
        .filter(|piece| !is_ignorable(*piece))
        .map(reference_look_alike)
        .collect();
    match pieces.as_slice() {
        [symbol @ ('_' | '-' | '.' | '$' | '@')] => *symbol,
        _ => reference_skeleton_symbol(character),
    }
}

fn reference_skeleton_symbol(character: char) -> char {
    if !character.is_alphabetic() || is_ignorable(character) {
        return character;
    }
    let skeleton: Vec<char> = skeleton_of(&character.to_string()).chars().collect();
    match skeleton.as_slice() {
        [symbol @ ('_' | '-' | '.' | '$' | '@')] => *symbol,
        _ => character,
    }
}

fn reference_spans(text: &str) -> Vec<(usize, usize)> {
    let mut units = String::new();
    let mut value_starts = Vec::new();
    let mut split_openings = Vec::new();
    for (offset, character) in text.char_indices() {
        let character_units = reference_units(character);
        let splits = character_units.len() > 1;
        for (index, unit) in character_units.into_iter().enumerate() {
            units.push(unit);
            value_starts.push(offset.saturating_add(character.len_utf8()));
            split_openings.push(splits && index == 0);
        }
    }
    let mut spans = Vec::new();
    for (((separator, character), value_start), opens_a_split_character) in
        units.char_indices().zip(value_starts).zip(split_openings)
    {
        let checked = opens_a_split_character || is_separator(character);
        if !checked || !reference_names_a_secret(reference_key_before(&units, separator)) {
            continue;
        }
        if let Some(span) = value_after(text, value_start, &mut LineBreaks::default()) {
            cover(&mut spans, span);
        }
    }
    spans
}

fn reference_units(character: char) -> Vec<char> {
    let pieces: Vec<char> = character.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
    let splits = !character.is_ascii()
        && !is_separator(character)
        && pieces.len() > 1
        && pieces.iter().copied().any(is_separator);
    if splits { pieces } else { vec![character] }
}

fn reference_key_before(text: &str, separator: usize) -> &str {
    let head = text
        .get(..separator)
        .unwrap_or_default()
        .trim_end_matches(|character: char| matches!(character, '"' | '\'') || character.is_whitespace());
    let key_start = head
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_key_character(*character))
        .last()
        .map_or(head.len(), |(index, _)| index);
    head.get(key_start..).unwrap_or_default()
}

fn reference_names_a_secret(key: &str) -> bool {
    let decoded = reference_decode(key);
    let after_last_symbol = decoded.rsplit(['$', '@']).next().unwrap_or_default();
    reference_reads_a_secret(&decoded)
        || reference_reads_a_secret(after_last_symbol)
        || reference_plural_names_a_secret(&decoded)
        || reference_word_break_follows_a_secret(&decoded)
        || reference_capital_run_follows_a_secret(&decoded)
        || reference_symbol_run_ends(&decoded)
            .filter_map(|end| decoded.get(end..))
            .any(|rest| PASS_WORDS.contains(&reference_fold_name(rest).as_str()))
}

fn reference_last_word_start(decoded: &str) -> usize {
    decoded
        .char_indices()
        .rev()
        .find(|(index, character)| {
            let next_word = decoded.get(*index..).unwrap_or_default().trim_start();
            character.is_whitespace() && next_word.starts_with(|first| !is_name_separator(first))
        })
        .map_or(0, |(index, character)| index.saturating_add(character.len_utf8()))
}

#[derive(Clone)]
struct ReferencePiece {
    piece: char,
    head: String,
    in_a_breaking_character: bool,
}

fn reference_pieces(decoded: &str, from: usize) -> Vec<ReferencePiece> {
    let mut pieces = Vec::new();
    for (index, character) in decoded.get(from..).unwrap_or_default().char_indices() {
        let mut head = decoded
            .get(..from.saturating_add(index))
            .unwrap_or_default()
            .to_owned();
        let folded: Vec<char> = character.nfkd().filter(|piece| !is_ignorable(*piece)).collect();
        let in_a_breaking_character =
            !character.is_ascii() && folded.iter().copied().any(reference_piece_breaks_a_word);
        for piece in folded {
            pieces.push(ReferencePiece {
                piece,
                head: head.clone(),
                in_a_breaking_character,
            });
            head.push(piece);
        }
    }
    pieces
}

fn reference_step(piece: char) -> char {
    if decimal_value(piece).is_some() {
        return 'd';
    }
    match unmarked_skeleton(&piece.to_string()).to_lowercase().as_str() {
        "e" => 'e',
        "s" => 's',
        _ => '?',
    }
}

fn reference_word_pieces(decoded: &str) -> Vec<ReferencePiece> {
    reference_pieces(decoded, reference_last_word_start(decoded))
}

fn reference_plural_ends_before(pieces: &[ReferencePiece], end: usize, reads: fn(&str) -> bool) -> bool {
    [1_usize, 2].into_iter().any(|width| {
        let Some(begin) = end.checked_sub(width) else {
            return false;
        };
        let steps: Vec<char> = pieces
            .get(begin..end)
            .unwrap_or_default()
            .iter()
            .map(|piece| reference_step(piece.piece))
            .collect();
        let inside_a_word = begin
            .checked_sub(1)
            .and_then(|before| pieces.get(before))
            .is_some_and(|before| !is_name_separator(before.piece));
        matches!(steps.as_slice(), ['s'] | ['e', 's'])
            && inside_a_word
            && pieces.get(begin).is_some_and(|piece| reads(&piece.head))
    })
}

fn reference_follows_a_secret(pieces: &[ReferencePiece], index: usize) -> bool {
    let head_reads_loosely = pieces
        .get(index)
        .is_some_and(|piece| reference_reads_loosely(&piece.head));
    head_reads_loosely || reference_plural_ends_before(pieces, index, reference_reads_loosely)
}

fn reference_latin_letter(piece: char) -> Option<char> {
    let folded: Vec<char> = if piece.is_ascii() {
        vec![piece]
    } else {
        skeleton_of(&piece.to_string())
            .chars()
            .filter(|letter| !is_ignorable(*letter))
            .collect()
    };
    match folded.as_slice() {
        [letter]
            if letter.is_ascii_alphabetic() && !(piece.is_lowercase() && letter.is_ascii_uppercase()) =>
        {
            Some(*letter)
        }
        _ => None,
    }
}

fn reference_reads_lowercase(piece: char) -> bool {
    reference_latin_letter(piece).is_some_and(|letter| letter.is_ascii_lowercase() && piece.is_lowercase())
}

fn reference_reads_capital(piece: char) -> bool {
    reference_latin_letter(piece).is_some_and(|letter| letter.is_ascii_uppercase())
}

fn reference_piece_breaks_a_word(piece: char) -> bool {
    !is_name_separator(piece) && !reference_reads_lowercase(piece)
}

fn reference_is_lowercase_latin(piece: &ReferencePiece) -> bool {
    !piece.in_a_breaking_character && reference_reads_lowercase(piece.piece)
}

fn reference_is_capital(piece: &ReferencePiece) -> bool {
    !piece.in_a_breaking_character && reference_reads_capital(piece.piece)
}

fn reference_continues_the_word(before: &ReferencePiece, after: &ReferencePiece) -> bool {
    reference_is_lowercase_latin(after) || (reference_is_capital(after) && reference_is_capital(before))
}

fn reference_breaks_the_word(before: &ReferencePiece, after: &ReferencePiece) -> bool {
    !is_name_separator(before.piece)
        && !is_name_separator(after.piece)
        && !reference_continues_the_word(before, after)
}

fn reference_word_break_follows_a_secret(decoded: &str) -> bool {
    let pieces = reference_word_pieces(decoded);
    pieces.windows(2).enumerate().any(|(index, pair)| {
        let [before, after] = pair else {
            return false;
        };
        reference_breaks_the_word(before, after)
            && reference_follows_a_secret(&pieces, index.saturating_add(1))
    })
}

fn reference_plural_names_a_secret(decoded: &str) -> bool {
    let pieces = reference_word_pieces(decoded);
    let trailing_separators = pieces
        .iter()
        .rev()
        .take_while(|piece| is_name_separator(piece.piece))
        .count();
    let end = pieces.len().saturating_sub(trailing_separators);
    reference_plural_ends_before(&pieces, end, reference_reads_a_secret)
}

fn reference_capital_run_follows_a_secret(decoded: &str) -> bool {
    let pieces = reference_word_pieces(decoded);
    pieces.windows(3).enumerate().any(|(index, triple)| {
        let [first, last_capital, lower] = triple else {
            return false;
        };
        reference_is_capital(first)
            && reference_is_capital(last_capital)
            && reference_is_lowercase_latin(lower)
            && reference_follows_a_secret(&pieces, index.saturating_add(1))
    })
}

fn reference_symbol_run_ends(decoded: &str) -> impl Iterator<Item = usize> + '_ {
    let is_symbol = |character: char| matches!(character, '$' | '@');
    decoded
        .char_indices()
        .zip(decoded.chars().skip(1))
        .filter(move |((_, character), next)| is_symbol(*character) && !is_symbol(*next))
        .map(|((index, character), _)| index.saturating_add(character.len_utf8()))
}

fn reference_reads_a_secret(decoded: &str) -> bool {
    reference_reads_a_secret_outside(decoded, ORDINARY_PASS_WORDS)
}

fn reference_reads_loosely(decoded: &str) -> bool {
    reference_reads_a_secret_outside(decoded, &[])
}

fn reference_reads_a_secret_outside(decoded: &str, ordinary: &[&str]) -> bool {
    reference_leet_readings(decoded)
        .iter()
        .any(|reading| reference_reads_as_written(reading, ordinary))
}

fn reference_leet_readings(decoded: &str) -> [String; 3] {
    let read_at_as = |at: char| {
        decoded
            .chars()
            .map(|character| match character {
                '$' => 's',
                '@' => at,
                other => other,
            })
            .collect()
    };
    [decoded.to_owned(), read_at_as('a'), read_at_as('e')]
}

fn reference_reads_as_written(decoded: &str, ordinary: &[&str]) -> bool {
    let joined = reference_fold_name(decoded);
    if SECRET_WORDS.iter().any(|word| joined.ends_with(word)) {
        return true;
    }
    let raw_last_word = decoded
        .trim_end_matches(is_name_separator)
        .rsplit(is_name_separator)
        .next()
        .unwrap_or_default();
    let last_word = reference_fold_name(raw_last_word);
    PASS_WORDS.contains(&joined.as_str())
        || reference_ends_on_a_field(&joined, &last_word)
        || (PASS_WORDS.iter().any(|word| last_word.ends_with(word))
            && !ordinary.iter().any(|word| skeleton_of(word) == last_word))
}

fn reference_ends_on_a_field(joined: &str, last_word: &str) -> bool {
    FIELD_WORDS.iter().any(|field| {
        let glued = last_word.strip_suffix(field).unwrap_or_default();
        let before = joined.strip_suffix(field).unwrap_or_default();
        PASS_WORDS.contains(&glued)
            || (!glued.is_empty() && SECRET_WORDS.iter().any(|word| before.ends_with(word)))
    })
}

fn reference_fold_name(decoded: &str) -> String {
    let stripped: String = decoded
        .nfkd()
        .filter(|character| !is_ignorable(*character) && !is_name_separator(*character))
        .collect();
    unmarked_skeleton(&stripped).to_lowercase()
}

fn reference_decode(name: &str) -> String {
    let mut decoded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(index) = rest.find("\\u") {
        decoded.push_str(rest.get(..index).unwrap_or_default());
        let after = rest.get(index.saturating_add(2)..).unwrap_or_default();
        if let Some(character) = hex_character(after.get(..4).unwrap_or_default()) {
            decoded.push(character);
            rest = after.get(4..).unwrap_or_default();
        } else {
            decoded.push_str("\\u");
            rest = after;
        }
    }
    decoded.push_str(rest);
    decoded.chars().map(reference_key_symbol).collect()
}

fn covers(outer: &[(usize, usize)], inner: &[(usize, usize)]) -> bool {
    inner.iter().all(|(start, end)| {
        outer
            .iter()
            .any(|(outer_start, outer_end)| outer_start <= start && end <= outer_end)
    })
}

fn random_text(state: &mut u64) -> String {
    let length = pick(state, 12).saturating_add(1);
    (0..length)
        .map(|_| TOKENS.get(pick(state, TOKENS.len())).copied().unwrap_or_default())
        .collect()
}

fn pick(state: &mut u64, bound: usize) -> usize {
    let modulus = u64::try_from(bound).unwrap_or(1).max(1);
    usize::try_from(next(state).checked_rem(modulus).unwrap_or(0)).unwrap_or(0)
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn the_scanner_redacts_every_span_the_reference_redacts_on_random_short_texts() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..200_000 {
        let text = random_text(&mut state);
        let reference = reference_spans(&text);
        assert!(covers(&keyed_spans(&text), &reference), "text: {text:?}");
    }
}

#[test]
fn every_decimal_digit_has_the_value_of_its_ascii_form_and_counts_up_in_blocks_of_ten() {
    let categories = CodePointMapData::<GeneralCategory>::new();
    let digits: Vec<char> = (0..=0x0010_FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|character| categories.get(*character) == GeneralCategory::DecimalNumber)
        .collect();
    assert!(digits.len() >= 600);
    for pair in digits.windows(2) {
        if let [before, after] = pair
            && u32::from(*after) == u32::from(*before) + 1
        {
            assert_eq!(
                decimal_value(*after),
                decimal_value(*before).map(|value| (value + 1) % 10),
                "U+{:04X} after U+{:04X}",
                u32::from(*after),
                u32::from(*before)
            );
        }
    }
    for digit in digits {
        let compatibility: Vec<char> = digit.nfkd().collect();
        if let [only] = compatibility.as_slice()
            && let Some(value) = only.to_digit(10)
        {
            assert_eq!(decimal_value(digit), Some(value), "U+{:04X}", u32::from(digit));
        }
    }
}
