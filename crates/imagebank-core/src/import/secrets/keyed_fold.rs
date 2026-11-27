use std::borrow::Cow;
#[cfg(test)]
use std::cell::Cell;

use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::keyed::{
    PASS_WORDS, SECRET_WORDS, hex_character, is_ignorable, is_key_character, is_name_separator,
};
use crate::confusables::skeleton_of;

const TAIL: usize = 16;
const ESCAPE_LENGTH: usize = 6;
const READINGS: usize = 4;

#[cfg(test)]
thread_local! {
    pub(super) static TAIL_PUSHES: Cell<usize> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Default)]
struct FoldedTail {
    total: usize,
    tail: [char; TAIL],
}

impl FoldedTail {
    fn push(&mut self, character: char) {
        #[cfg(test)]
        TAIL_PUSHES.with(|count| count.set(count.get().saturating_add(1)));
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

#[derive(Clone, Default)]
struct Readings {
    shared: FoldedTail,
    forks: Option<Box<[FoldedTail; READINGS]>>,
}

impl Readings {
    fn any_tail(&self, mut check: impl FnMut(&FoldedTail) -> bool) -> bool {
        match &self.forks {
            Some(forks) => forks.iter().any(check),
            None => check(&self.shared),
        }
    }

    fn ends_with_any(&self, words: &[&str]) -> bool {
        words
            .iter()
            .any(|word| self.any_tail(|tail| tail.ends_with(word)))
    }

    fn is_any(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.any_tail(|tail| tail.is(word)))
    }

    fn push_shared(&mut self, characters: &str) {
        match self.forks.as_deref_mut() {
            Some(forks) => {
                for tail in forks {
                    push_all(tail, characters.chars());
                }
            }
            None => push_all(&mut self.shared, characters.chars()),
        }
    }

    fn forked(&mut self) -> &mut Box<[FoldedTail; READINGS]> {
        let shared = self.shared;
        self.forks.get_or_insert_with(|| Box::new([shared; READINGS]))
    }

    fn push_digit(&mut self, digit: u32, skeleton: &str) {
        let digit_character = char::from_digit(digit, 10);
        let [plain, spelled, leet_l, leet_i] = self.forked().as_mut();
        push_all(plain, digit_character);
        push_all(spelled, skeleton.chars());
        push_all(leet_l, leet_letter(digit, 'l').or(digit_character));
        push_all(leet_i, leet_letter(digit, 'i').or(digit_character));
    }

    fn push_symbol(&mut self, symbol: char, skeleton: &str) {
        match leet_symbol(symbol)
            .map(String::from)
            .filter(|leet| leet != skeleton)
        {
            None => self.push_shared(skeleton),
            Some(leet) => {
                let [plain, spelled, leet_l, leet_i] = self.forked().as_mut();
                push_all(plain, skeleton.chars());
                push_all(spelled, skeleton.chars());
                push_all(leet_l, leet.chars());
                push_all(leet_i, leet.chars());
            }
        }
    }
}

#[derive(Clone, Default)]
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

    #[inline]
    fn finish(&self) -> Cow<'_, Readings> {
        if self.unescaper.held_length == 0 {
            return Cow::Borrowed(&self.readings);
        }
        let mut unescaper = self.unescaper;
        let mut readings = self.readings.clone();
        unescaper.flush(&mut |decoded| fold_character(decoded, &mut readings));
        Cow::Owned(readings)
    }
}

fn fold_character(character: char, readings: &mut Readings) {
    for piece in character.nfkd() {
        if is_ignorable(piece) || is_name_separator(piece) {
            continue;
        }
        let skeleton = skeleton_of(&piece.to_string());
        match decimal_value(piece) {
            Some(digit) => readings.push_digit(digit, &skeleton),
            None => readings.push_symbol(piece, &skeleton),
        }
    }
}

fn push_all(tail: &mut FoldedTail, characters: impl IntoIterator<Item = char>) {
    for character in characters {
        tail.push(character);
    }
}

fn leet_symbol(symbol: char) -> Option<char> {
    match symbol {
        '$' => Some('s'),
        '@' => Some('a'),
        _ => None,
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

#[derive(Clone, Default)]
struct KeyRun {
    whole: NameStream,
    last_word: NameStream,
    after_symbol: Option<NameStream>,
}

impl KeyRun {
    fn push(&mut self, character: char) {
        self.whole.push(character);
        if leet_symbol(character).is_some() {
            self.after_symbol = Some(NameStream::default());
        } else if let Some(after_symbol) = &mut self.after_symbol {
            after_symbol.push(character);
        }
        if is_name_separator(character) {
            self.last_word = NameStream::default();
        } else {
            self.last_word.push(character);
        }
    }

    #[inline]
    fn names_a_secret(&self) -> bool {
        names_a_secret_key(&self.whole.finish())
            || self.last_word.finish().is_any(PASS_WORDS)
            || self
                .after_symbol
                .as_ref()
                .is_some_and(|after_symbol| names_a_secret_key(&after_symbol.finish()))
    }
}

fn names_a_secret_key(key: &Readings) -> bool {
    key.ends_with_any(SECRET_WORDS) || key.is_any(PASS_WORDS)
}

#[derive(Clone, Default)]
pub(super) struct KeyScan {
    run: KeyRun,
    head: KeyRun,
    pending: bool,
}

impl KeyScan {
    #[inline]
    pub(super) fn names_a_secret(&self) -> bool {
        if self.pending {
            self.run.names_a_secret()
        } else {
            self.head.names_a_secret()
        }
    }

    fn settle(&mut self) {
        if self.pending {
            self.head = self.run.clone();
            self.pending = false;
        }
    }

    pub(super) fn advance(&mut self, character: char) {
        match character {
            '"' | '\'' => {
                self.settle();
                self.run = KeyRun::default();
            }
            whitespace if whitespace.is_whitespace() => {
                self.settle();
                self.run.push(whitespace);
            }
            key if is_key_character(key) => {
                self.run.push(key);
                self.pending = true;
            }
            _ => {
                self.run = KeyRun::default();
                self.head = KeyRun::default();
                self.pending = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{KeyScan, TAIL_PUSHES};

    fn tail_pushes_while_advancing(text: &str) -> usize {
        TAIL_PUSHES.with(|count| count.set(0));
        let mut scan = KeyScan::default();
        for character in text.chars() {
            scan.advance(character);
        }
        TAIL_PUSHES.with(Cell::get)
    }

    #[test]
    fn a_plain_name_character_is_pushed_once_per_stream() {
        let name = "a".repeat(1000);
        assert_eq!(tail_pushes_while_advancing(&name), 2 * 1000);
    }
}
