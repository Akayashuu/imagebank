use std::borrow::Cow;
use std::cell::RefCell;
use std::mem;
use std::rc::Rc;
use std::sync::LazyLock;

use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::character_memo::CharacterMemo;
use super::keyed::{
    ORDINARY_PASS_WORDS, PASS_WORDS, SECRET_WORDS, as_key_symbol, is_ignorable, is_key_character,
    is_name_separator,
};
use crate::confusables::skeleton_of;
use suffix::{Prefix, SuffixMark, SuffixPieces};
use tail::FoldedTail;
use unescaper::Unescaper;

mod suffix;
mod tail;
mod unescaper;

const READINGS: usize = 5;

#[derive(Clone, Default)]
struct Readings {
    shared: FoldedTail,
    forks: Option<Box<[FoldedTail; READINGS]>>,
    forked: bool,
}

impl Readings {
    fn clear(&mut self) {
        self.shared = FoldedTail::default();
        self.forked = false;
    }

    fn live_forks(&self) -> Option<&[FoldedTail; READINGS]> {
        self.forks.as_deref().filter(|_| self.forked)
    }

    fn any_tail(&self, mut check: impl FnMut(&FoldedTail) -> bool) -> bool {
        match self.live_forks() {
            Some(forks) => forks.iter().any(check),
            None => check(&self.shared),
        }
    }

    fn longest(&self) -> usize {
        self.live_forks().map_or(self.shared.total, |forks| {
            forks.iter().map(|tail| tail.total).max().unwrap_or_default()
        })
    }

    fn shortest(&self) -> usize {
        self.live_forks().map_or(self.shared.total, |forks| {
            forks.iter().map(|tail| tail.total).min().unwrap_or_default()
        })
    }

    fn could_be_a_pass_word(&self) -> bool {
        self.shortest() <= *LONGEST_PASS_WORD
    }

    fn could_hold_a_name(&self) -> bool {
        self.longest() >= *SHORTEST_NAME
    }

    fn ends_with_any(&self, words: &[&str]) -> bool {
        self.any_tail(|tail| tail.candidates(words).any(|word| tail.ends_with(word)))
    }

    fn is_any(&self, words: &[&str]) -> bool {
        self.any_tail(|tail| tail.candidates(words).any(|word| tail.is(word)))
    }

    fn ends_with_a_pass_word_outside(&self, ordinary: &[String]) -> bool {
        self.any_tail(|tail| {
            tail.candidates(PASS_WORDS).any(|word| tail.ends_with(word))
                && !ordinary.iter().any(|word| tail.is(word))
        })
    }

    fn push_shared(&mut self, characters: &str) {
        let forked = self.forked;
        match self.forks.as_deref_mut().filter(|_| forked) {
            Some(forks) => {
                for tail in forks {
                    push_all(tail, characters.chars());
                }
            }
            None => push_all(&mut self.shared, characters.chars()),
        }
    }

    fn forked(&mut self) -> &mut [FoldedTail; READINGS] {
        let shared = self.shared;
        let forking = !self.forked;
        self.forked = true;
        let forks = self.forks.get_or_insert_with(|| Box::new([shared; READINGS]));
        if forking {
            **forks = [shared; READINGS];
        }
        forks
    }

    fn push_digit(&mut self, digit: u32, skeleton: &str) {
        let digit_character = char::from_digit(digit, 10);
        let [plain, spelled, leet_l, leet_i, leet_e] = self.forked();
        push_all(plain, digit_character);
        push_all(spelled, skeleton.chars());
        push_all(leet_l, leet_letter(digit, 'l').or(digit_character));
        push_all(leet_i, leet_letter(digit, 'i').or(digit_character));
        push_all(leet_e, leet_letter(digit, 'i').or(digit_character));
    }

    fn push_symbol(&mut self, symbol: char, skeleton: &str) {
        match leet_symbol(symbol).filter(|(leet, _)| !skeleton.chars().eq([*leet])) {
            None => self.push_shared(skeleton),
            Some((leet, second_leet)) => {
                let [plain, spelled, leet_l, leet_i, leet_e] = self.forked();
                push_all(plain, skeleton.chars());
                push_all(spelled, skeleton.chars());
                leet_l.push(leet);
                leet_i.push(leet);
                leet_e.push(second_leet);
            }
        }
    }
}

struct FoldedPiece {
    piece: char,
    digit: Option<u32>,
    skeleton: Box<str>,
}

thread_local! {
    static FOLDED_PIECES: RefCell<CharacterMemo<Rc<[FoldedPiece]>>> = RefCell::new(CharacterMemo::new());
}

fn fold_character(character: char, readings: &mut Readings) {
    if character.is_ascii() {
        fold_piece(character, readings);
        return;
    }
    let pieces = FOLDED_PIECES.with_borrow_mut(|memo| memo.reading(character, folded_pieces_of));
    for folded in pieces.iter() {
        push_piece(folded.piece, folded.digit, &folded.skeleton, readings);
    }
}

fn folded_pieces_of(character: char) -> Rc<[FoldedPiece]> {
    character
        .nfkd()
        .filter(|piece| !is_folded_away(*piece))
        .map(|piece| FoldedPiece {
            piece,
            digit: decimal_value(piece),
            skeleton: String::from(piece_skeleton(piece)).into_boxed_str(),
        })
        .collect()
}

fn fold_piece(piece: char, readings: &mut Readings) {
    if !is_folded_away(piece) {
        push_piece(piece, decimal_value(piece), &piece_skeleton(piece), readings);
    }
}

fn is_folded_away(piece: char) -> bool {
    is_ignorable(piece) || is_name_separator(piece)
}

fn push_piece(piece: char, digit: Option<u32>, skeleton: &str, readings: &mut Readings) {
    match digit {
        Some(digit) => readings.push_digit(digit, skeleton),
        None => readings.push_symbol(piece, skeleton),
    }
}

static ASCII_SKELETONS: LazyLock<Vec<String>> = LazyLock::new(|| {
    (0..=127_u8)
        .map(|byte| skeleton_of(&char::from(byte).to_string()))
        .collect()
});

fn piece_skeleton(piece: char) -> Cow<'static, str> {
    u8::try_from(piece)
        .ok()
        .and_then(|byte| ASCII_SKELETONS.get(usize::from(byte)))
        .map_or_else(
            || Cow::Owned(unmarked_skeleton(&piece.to_string())),
            |skeleton| Cow::Borrowed(skeleton.as_str()),
        )
}

pub(super) fn unmarked_skeleton(text: &str) -> String {
    skeleton_of(text)
        .chars()
        .filter(|piece| !is_ignorable(*piece))
        .collect()
}

fn push_all(tail: &mut FoldedTail, characters: impl IntoIterator<Item = char>) {
    for character in characters {
        tail.push(character);
    }
}

fn leet_symbol(symbol: char) -> Option<(char, char)> {
    match symbol {
        '$' => Some(('s', 's')),
        '@' => Some(('a', 'e')),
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

const RESTARTS: usize = 4;

#[derive(Clone, Default)]
struct SymbolRestarts {
    readings: [Readings; RESTARTS],
    newest: usize,
    in_run: bool,
    seen: bool,
}

impl SymbolRestarts {
    fn clear(&mut self) {
        for readings in &mut self.readings {
            readings.clear();
        }
        self.in_run = false;
        self.seen = false;
    }

    fn push(&mut self, decoded: char, symbol: bool) {
        if symbol {
            self.in_run = true;
            self.seen = true;
        } else if mem::take(&mut self.in_run) {
            self.newest = self.newest.saturating_add(1) % RESTARTS;
            if let Some(readings) = self.readings.get_mut(self.newest) {
                readings.clear();
            }
        }
        if !self.seen {
            return;
        }
        for readings in self
            .readings
            .iter_mut()
            .filter(|readings| readings.could_be_a_pass_word())
        {
            fold_character(decoded, readings);
        }
    }

    fn hold_a_pass_word(&self) -> bool {
        self.seen && self.readings.iter().any(|readings| readings.is_any(PASS_WORDS))
    }
}

#[derive(Clone, Default)]
struct KeyNames {
    whole: Readings,
    last_word: Readings,
    after_last_symbol: Readings,
    restarts: SymbolRestarts,
    word_break: bool,
    suffix: SuffixMark,
}

impl KeyNames {
    fn clear(&mut self) {
        self.whole.clear();
        self.last_word.clear();
        self.after_last_symbol.clear();
        self.restarts.clear();
        self.word_break = false;
        self.suffix.clear();
    }

    fn push(&mut self, raw: char) {
        let decoded = as_key_symbol(raw);
        let pieces = SuffixPieces::of(decoded);
        if !pieces.as_slice().is_empty() && self.suffix.begin(decoded) {
            for (index, piece) in pieces.as_slice().iter().enumerate() {
                let prefix = if index == 0 && self.suffix.needs_the_prefix(*piece) {
                    self.prefix()
                } else {
                    Prefix::default()
                };
                self.suffix.push(*piece, prefix);
            }
        }
        fold_character(decoded, &mut self.whole);
        let symbol = leet_symbol(decoded).is_some();
        self.restarts.push(decoded, symbol);
        if symbol {
            self.after_last_symbol.clear();
        } else if self.restarts.seen {
            fold_character(decoded, &mut self.after_last_symbol);
        }
        if is_name_separator(decoded) {
            self.word_break = true;
        } else {
            if mem::take(&mut self.word_break) {
                self.last_word.clear();
            }
            fold_character(decoded, &mut self.last_word);
        }
    }

    fn names_a_secret(&self) -> bool {
        self.names_a_secret_outside(&ORDINARY_PASS_SKELETONS)
    }

    fn prefix(&self) -> Prefix {
        if self.names_a_secret() {
            Prefix::Strict
        } else if self.names_a_secret_outside(&[]) {
            Prefix::Loose
        } else {
            Prefix::None
        }
    }

    fn names_a_secret_outside(&self, ordinary: &[String]) -> bool {
        names_a_secret_key(&self.whole)
            || self.last_word.ends_with_a_pass_word_outside(ordinary)
            || (self.restarts.seen && names_a_secret_key(&self.after_last_symbol))
            || self.restarts.hold_a_pass_word()
            || self.suffix.holds_a_secret()
    }
}

#[derive(Clone, Default)]
struct KeyRun {
    unescaper: Unescaper,
    names: KeyNames,
}

impl KeyRun {
    fn clear(&mut self) {
        self.unescaper = Unescaper::default();
        self.names.clear();
    }

    fn push(&mut self, character: char) {
        let names = &mut self.names;
        self.unescaper.feed(character, &mut |decoded| names.push(decoded));
    }

    #[inline]
    fn finish(&self) -> Cow<'_, KeyNames> {
        if self.unescaper.held_length == 0 {
            return Cow::Borrowed(&self.names);
        }
        let mut unescaper = self.unescaper;
        let mut names = self.names.clone();
        unescaper.flush(&mut |decoded| names.push(decoded));
        Cow::Owned(names)
    }

    #[inline]
    fn names_a_secret(&self) -> bool {
        self.finish().names_a_secret()
    }
}

fn names_a_secret_key(key: &Readings) -> bool {
    key.could_hold_a_name() && (key.ends_with_any(SECRET_WORDS) || key.is_any(PASS_WORDS))
}

static ORDINARY_PASS_SKELETONS: LazyLock<Box<[String]>> =
    LazyLock::new(|| ORDINARY_PASS_WORDS.iter().map(|word| skeleton_of(word)).collect());

static LONGEST_PASS_WORD: LazyLock<usize> = LazyLock::new(|| {
    PASS_WORDS
        .iter()
        .map(|word| word.chars().count())
        .max()
        .unwrap_or_default()
});

static SHORTEST_NAME: LazyLock<usize> = LazyLock::new(|| {
    SECRET_WORDS
        .iter()
        .chain(PASS_WORDS)
        .map(|word| word.chars().count())
        .min()
        .unwrap_or_default()
});

#[derive(Clone, Copy, Default)]
enum Head {
    #[default]
    Kept,
    Pending,
    InRun {
        deferred: char,
    },
}

#[derive(Clone, Default)]
pub(super) struct KeyScan {
    run: KeyRun,
    head: KeyRun,
    state: Head,
}

impl KeyScan {
    #[inline]
    pub(super) fn names_a_secret(&self) -> bool {
        match self.state {
            Head::Kept => self.head.names_a_secret(),
            Head::Pending | Head::InRun { .. } => self.run.names_a_secret(),
        }
    }

    pub(super) fn advance(&mut self, raw: char) {
        match as_key_symbol(raw) {
            '"' | '\'' => {
                if !matches!(self.state, Head::Kept) {
                    mem::swap(&mut self.head, &mut self.run);
                }
                self.run.clear();
                self.state = Head::Kept;
            }
            whitespace if whitespace.is_whitespace() => match self.state {
                Head::Pending => self.state = Head::InRun { deferred: whitespace },
                Head::InRun { .. } => {}
                Head::Kept => self.run.push(whitespace),
            },
            key if is_key_character(key) => {
                if let Head::InRun { deferred } = self.state {
                    self.run.push(deferred);
                }
                self.run.push(key);
                self.state = Head::Pending;
            }
            _ => {
                self.run.clear();
                self.head.clear();
                self.state = Head::Kept;
            }
        }
    }
}

#[cfg(test)]
mod tests;
