use std::borrow::Cow;
#[cfg(test)]
use std::cell::Cell;
use std::mem;
use std::sync::LazyLock;

use super::keyed::{
    FIELD_WORDS, ORDINARY_PASS_WORDS, PASS_WORDS, SECRET_WORDS, as_key_symbol, is_key_character,
    is_name_separator,
};
use crate::confusables::skeleton_of;
use pieces::{FoldedPiece, Pieces, leet_letter, leet_symbol};
use suffix::{Prefix, SuffixMark, SuffixPiece};
use tail::FoldedTail;
use unescaper::Unescaper;

pub(super) mod pieces;
mod suffix;
mod tail;
mod unescaper;

const READINGS: usize = 5;

#[cfg(test)]
thread_local! {
    pub(super) static NAME_SCANS: Cell<usize> = const { Cell::new(0) };
}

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

fn fold_piece(folded: &FoldedPiece, readings: &mut Readings) {
    if !folded.is_folded_away() {
        push_piece(folded.piece, folded.digit, &folded.skeleton, readings);
    }
}

fn push_piece(piece: char, digit: Option<u32>, skeleton: &str, readings: &mut Readings) {
    match digit {
        Some(digit) => readings.push_digit(digit, skeleton),
        None => readings.push_symbol(piece, skeleton),
    }
}

fn push_all(tail: &mut FoldedTail, characters: impl IntoIterator<Item = char>) {
    for character in characters {
        tail.push(character);
    }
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

    fn mark(&mut self, symbol: bool) {
        if symbol {
            self.in_run = true;
            self.seen = true;
        } else if mem::take(&mut self.in_run) {
            self.newest = self.newest.saturating_add(1) % RESTARTS;
            if let Some(readings) = self.readings.get_mut(self.newest) {
                readings.clear();
            }
        }
    }

    fn fold(&mut self, folded: &FoldedPiece) {
        if !self.seen {
            return;
        }
        for readings in self
            .readings
            .iter_mut()
            .filter(|readings| readings.could_be_a_pass_word())
        {
            fold_piece(folded, readings);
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
        let pieces = Pieces::of(decoded);
        let Some((first, rest)) = pieces.as_slice().split_first() else {
            self.enter(decoded);
            return;
        };
        let reads_the_suffix = self.suffix.begin(decoded);
        if reads_the_suffix {
            self.push_suffix(first.suffix);
        }
        self.enter(decoded);
        self.fold(first, decoded);
        for folded in rest {
            if reads_the_suffix {
                self.push_suffix(folded.suffix);
            }
            self.fold(folded, decoded);
        }
    }

    fn push_suffix(&mut self, piece: SuffixPiece) {
        let prefix = if self.suffix.needs_the_prefix(piece) {
            self.prefix()
        } else {
            Prefix::default()
        };
        self.suffix.push(piece, prefix);
    }

    fn enter(&mut self, decoded: char) {
        let symbol = leet_symbol(decoded).is_some();
        self.restarts.mark(symbol);
        if symbol {
            self.after_last_symbol.clear();
        }
        if is_name_separator(decoded) {
            self.word_break = true;
        } else if mem::take(&mut self.word_break) {
            self.last_word.clear();
        }
    }

    fn fold(&mut self, folded: &FoldedPiece, decoded: char) {
        fold_piece(folded, &mut self.whole);
        self.restarts.fold(folded);
        if self.restarts.seen && leet_symbol(decoded).is_none() {
            fold_piece(folded, &mut self.after_last_symbol);
        }
        if !is_name_separator(decoded) {
            fold_piece(folded, &mut self.last_word);
        }
    }

    fn names_a_secret(&self) -> bool {
        self.names_a_secret_outside(&ORDINARY_PASS_SKELETONS)
    }

    fn prefix(&self) -> Prefix {
        if !self.names_a_secret_outside(&[]) {
            Prefix::None
        } else if self.names_a_secret() {
            Prefix::Strict
        } else {
            Prefix::Loose
        }
    }

    fn names_a_secret_outside(&self, ordinary: &[String]) -> bool {
        #[cfg(test)]
        NAME_SCANS.with(|scans| scans.set(scans.get().saturating_add(1)));
        names_a_secret_key(&self.whole)
            || self.last_word.ends_with_a_pass_word_outside(ordinary)
            || self.names_a_field_of_a_secret()
            || (self.restarts.seen && names_a_secret_key(&self.after_last_symbol))
            || self.restarts.hold_a_pass_word()
            || self.suffix.holds_a_secret()
    }

    fn names_a_field_of_a_secret(&self) -> bool {
        self.last_word.any_tail(is_a_field_of_a_pass_word)
            || self.ends_on_fields_glued_to_a_secret()
            || (self.restarts.seen && self.after_last_symbol.any_tail(is_a_field_of_a_pass_word))
    }

    fn ends_on_fields_glued_to_a_secret(&self) -> bool {
        let last_word = self.last_word.longest();
        self.whole.any_tail(|whole| {
            whole.any_run_of(&FIELD_SPELLINGS, |fields| {
                last_word > fields && whole.holds_a_name_before(SECRET_WORDS, fields)
            })
        })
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

fn is_a_field_of_a_pass_word(name: &FoldedTail) -> bool {
    name.any_run_of(&FIELD_SPELLINGS, |fields| {
        name.is_only_a_name_before(PASS_WORDS, fields)
    })
}

fn names_a_secret_key(key: &Readings) -> bool {
    key.could_hold_a_name() && (key.ends_with_any(SECRET_WORDS) || key.is_any(PASS_WORDS))
}

static ORDINARY_PASS_SKELETONS: LazyLock<Box<[String]>> =
    LazyLock::new(|| ORDINARY_PASS_WORDS.iter().map(|word| skeleton_of(word)).collect());

static FIELD_SPELLINGS: LazyLock<Box<[String]>> = LazyLock::new(|| {
    let folded = FIELD_WORDS.iter().map(|word| skeleton_of(word));
    let mut spellings: Vec<String> = FIELD_WORDS
        .iter()
        .copied()
        .map(str::to_owned)
        .chain(folded)
        .collect();
    spellings.sort_unstable();
    spellings.dedup();
    spellings.into()
});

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
