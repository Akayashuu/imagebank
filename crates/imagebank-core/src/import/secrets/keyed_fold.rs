use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::keyed::{
    PASS_WORDS, SECRET_WORDS, hex_character, is_ignorable, is_key_character, is_name_separator,
};
use crate::confusables::skeleton_of;

const TAIL: usize = 16;
const ESCAPE_LENGTH: usize = 6;

#[derive(Clone, Copy, Default)]
struct FoldedTail {
    total: usize,
    tail: [char; TAIL],
}

impl FoldedTail {
    fn push(&mut self, character: char) {
        self.total = self.total.saturating_add(1);
        self.tail.rotate_left(1);
        if let Some(last) = self.tail.last_mut() {
            *last = character;
        }
    }

    fn ends_with(&self, word: &str) -> bool {
        let length = word.chars().count();
        length <= TAIL
            && self.total >= length
            && word
                .chars()
                .rev()
                .zip(self.tail.iter().rev())
                .all(|(expected, actual)| expected == *actual)
    }

    fn is(&self, word: &str) -> bool {
        self.total == word.chars().count() && self.ends_with(word)
    }
}

#[derive(Clone, Copy, Default)]
struct Unescaper {
    held: [char; ESCAPE_LENGTH],
    held_length: usize,
}

impl Unescaper {
    fn feed(&mut self, character: char, emit: &mut impl FnMut(char)) {
        match self.held_length {
            0 if character == '\\' => self.hold(character),
            0 => emit(character),
            1 if character == 'u' => self.hold(character),
            2..=5 if character.is_ascii_hexdigit() => {
                self.hold(character);
                if self.held_length == ESCAPE_LENGTH {
                    self.resolve(emit);
                }
            }
            _ => {
                self.flush(emit);
                self.feed(character, emit);
            }
        }
    }

    fn hold(&mut self, character: char) {
        if let Some(slot) = self.held.get_mut(self.held_length) {
            *slot = character;
            self.held_length = self.held_length.saturating_add(1);
        }
    }

    fn resolve(&mut self, emit: &mut impl FnMut(char)) {
        let hex: String = self.held.iter().skip(2).collect();
        match hex_character(&hex) {
            Some(decoded) => {
                self.held_length = 0;
                emit(decoded);
            }
            None => self.flush(emit),
        }
    }

    fn flush(&mut self, emit: &mut impl FnMut(char)) {
        let length = self.held_length;
        self.held_length = 0;
        for character in self.held.iter().take(length) {
            emit(*character);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Readings {
    value: FoldedTail,
    skeleton: FoldedTail,
    leet_l: FoldedTail,
    leet_i: FoldedTail,
}

impl Readings {
    fn tails(&self) -> [&FoldedTail; 4] {
        [&self.value, &self.skeleton, &self.leet_l, &self.leet_i]
    }

    fn ends_with_any(&self, words: &[&str]) -> bool {
        words
            .iter()
            .any(|word| self.tails().iter().any(|tail| tail.ends_with(word)))
    }

    fn is_any(&self, words: &[&str]) -> bool {
        words
            .iter()
            .any(|word| self.tails().iter().any(|tail| tail.is(word)))
    }
}

#[derive(Clone, Copy, Default)]
struct NameStream {
    unescaper: Unescaper,
    readings: Readings,
}

impl NameStream {
    fn push(&mut self, character: char) {
        let readings = &mut self.readings;
        self.unescaper
            .feed(character, &mut |decoded| fold_character(decoded, readings));
    }

    fn finish(self) -> Readings {
        let Self {
            mut unescaper,
            mut readings,
        } = self;
        unescaper.flush(&mut |decoded| fold_character(decoded, &mut readings));
        readings
    }
}

fn fold_character(character: char, readings: &mut Readings) {
    for piece in character.nfkd() {
        if is_ignorable(piece) || is_name_separator(piece) {
            continue;
        }
        let skeleton = skeleton_of(&piece.to_string());
        match decimal_value(piece) {
            Some(digit) => push_digit(readings, digit, &skeleton),
            None => push_symbol(readings, piece, &skeleton),
        }
    }
}

fn push_digit(readings: &mut Readings, digit: u32, skeleton: &str) {
    let digit_character = char::from_digit(digit, 10);
    push_all(&mut readings.value, digit_character);
    push_all(&mut readings.skeleton, skeleton.chars());
    push_all(&mut readings.leet_l, leet_letter(digit, 'l').or(digit_character));
    push_all(&mut readings.leet_i, leet_letter(digit, 'i').or(digit_character));
}

fn push_symbol(readings: &mut Readings, symbol: char, skeleton: &str) {
    push_all(&mut readings.value, skeleton.chars());
    push_all(&mut readings.skeleton, skeleton.chars());
    let leet = leet_symbol(symbol).map_or_else(|| skeleton.to_owned(), String::from);
    push_all(&mut readings.leet_l, leet.chars());
    push_all(&mut readings.leet_i, leet.chars());
}

fn leet_symbol(symbol: char) -> Option<char> {
    match symbol {
        '$' => Some('s'),
        '@' => Some('a'),
        _ => None,
    }
}

fn push_all(tail: &mut FoldedTail, characters: impl IntoIterator<Item = char>) {
    for character in characters {
        tail.push(character);
    }
}

fn leet_letter(digit: u32, one: char) -> Option<char> {
    match digit {
        0 => Some('o'),
        1 => Some(one),
        3 => Some('e'),
        4 => Some('a'),
        5 => Some('s'),
        7 => Some('t'),
        _ => None,
    }
}

pub(super) fn decimal_value(character: char) -> Option<u32> {
    if character.is_ascii_digit() {
        return character.to_digit(10);
    }
    if !is_decimal(character) {
        return None;
    }
    let code = u32::from(character);
    let mut first = code;
    while let Some(previous) = first.checked_sub(1).and_then(char::from_u32) {
        if !is_decimal(previous) {
            break;
        }
        first = first.saturating_sub(1);
    }
    Some(code.saturating_sub(first) % 10)
}

fn is_decimal(character: char) -> bool {
    CodePointMapData::<GeneralCategory>::new().get(character) == GeneralCategory::DecimalNumber
}

#[derive(Clone, Copy, Default)]
struct KeyRun {
    whole: NameStream,
    last_word: NameStream,
}

impl KeyRun {
    fn push(&mut self, character: char) {
        self.whole.push(character);
        if is_name_separator(character) {
            self.last_word = NameStream::default();
        } else {
            self.last_word.push(character);
        }
    }

    fn names_a_secret(self) -> bool {
        let whole = self.whole.finish();
        let last_word = self.last_word.finish();
        whole.ends_with_any(SECRET_WORDS) || whole.is_any(PASS_WORDS) || last_word.is_any(PASS_WORDS)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct KeyScan {
    run: KeyRun,
    head: KeyRun,
}

impl KeyScan {
    pub(super) fn names_a_secret(self) -> bool {
        self.head.names_a_secret()
    }

    pub(super) fn advance(&mut self, character: char) {
        match character {
            '"' | '\'' => self.run = KeyRun::default(),
            whitespace if whitespace.is_whitespace() => self.run.push(whitespace),
            key if is_key_character(key) => {
                self.run.push(key);
                self.head = self.run;
            }
            _ => {
                self.run = KeyRun::default();
                self.head = KeyRun::default();
            }
        }
    }
}
