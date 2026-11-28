use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::keyed::{as_key_symbol, is_colon_or_equals_look_alike, is_ignorable};

pub(super) const UNSPACED_PROSE_PUNCTUATION: [char; 22] = [
    '\u{2014}', '\u{2015}', '\u{2e3a}', '\u{2e3b}', '\u{fe31}', '\u{3001}', '\u{3002}', '\u{3009}',
    '\u{300b}', '\u{300d}', '\u{300f}', '\u{3011}', '\u{ff01}', '\u{ff09}', '\u{ff0c}', '\u{ff0e}',
    '\u{ff1f}', '\u{ff3d}', '\u{ff5d}', '\u{ff61}', '\u{ff63}', '\u{ff64}',
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Punctuation {
    Unspaced,
    Dash,
    Stop,
}

impl Punctuation {
    fn of(character: char) -> Option<Self> {
        if is_colon_or_equals_look_alike(character) {
            None
        } else if UNSPACED_PROSE_PUNCTUATION.contains(&character) {
            Some(Self::Unspaced)
        } else if as_key_symbol(character) == '-' {
            Some(Self::Dash)
        } else if is_sentence_stop(character) {
            Some(Self::Stop)
        } else {
            None
        }
    }
}

const PROSE_SECRET_WORDS: [&str; 8] = [
    "pass",
    "password",
    "passphrase",
    "secret",
    "token",
    "credential",
    "credentials",
    "authorization",
];

const LONGEST_PROSE_SECRET_WORD: usize = 13;

const LONGEST_PROSE_WORD: usize = 64;

const LONGEST_CLOSING_RUN: usize = 8;

#[derive(Default)]
pub(super) struct ProseBreaks {
    start: usize,
    end: usize,
    ends_with_prose: bool,
}

impl ProseBreaks {
    pub(super) fn ends_a_sentence(&mut self, text: &str, separator: usize, character: char) -> bool {
        match Punctuation::of(character) {
            None => false,
            Some(Punctuation::Unspaced) => {
                follows_a_bare_secret_word(text, separator)
                    && next_word_reads_as_prose(
                        text.get(separator.saturating_add(character.len_utf8())..)
                            .unwrap_or_default(),
                    )
            }
            Some(kind) => {
                if !(self.start..self.end).contains(&separator) {
                    self.measure_run(text, separator, kind);
                }
                self.ends_with_prose
            }
        }
    }

    fn measure_run(&mut self, text: &str, separator: usize, kind: Punctuation) {
        let run = text.get(separator..).unwrap_or_default();
        let rest = run.trim_start_matches(|character| Punctuation::of(character) == Some(kind));
        self.start = separator;
        self.end = separator.saturating_add(run.len().saturating_sub(rest.len()));
        let spaced = kind != Punctuation::Dash || follows_whitespace(text, separator);
        self.ends_with_prose = spaced
            && rest.chars().next().is_none_or(char::is_whitespace)
            && follows_a_bare_secret_word(text, separator)
            && next_word_reads_as_prose(rest);
    }
}

fn follows_a_bare_secret_word(text: &str, position: usize) -> bool {
    let before = text.get(..position).unwrap_or_default().trim_end();
    let word_start = before
        .char_indices()
        .rev()
        .take(LONGEST_PROSE_SECRET_WORD.saturating_add(1))
        .take_while(|(_, character)| character.is_ascii_lowercase())
        .last()
        .map_or(before.len(), |(index, _)| index);
    let word = before.get(word_start..).unwrap_or_default();
    PROSE_SECRET_WORDS.contains(&word)
        && before
            .get(..word_start)
            .and_then(|head| head.chars().next_back())
            .is_none_or(opens_a_bare_word)
}

fn opens_a_bare_word(character: char) -> bool {
    character.is_whitespace()
        || matches!(character, '"' | '\'' | '`')
        || matches!(
            CodePointMapData::<GeneralCategory>::new().get(character),
            GeneralCategory::OpenPunctuation
                | GeneralCategory::InitialPunctuation
                | GeneralCategory::OtherLetter
        )
}

fn follows_whitespace(text: &str, separator: usize) -> bool {
    text.get(..separator)
        .and_then(|before| before.chars().next_back())
        .is_some_and(char::is_whitespace)
}

fn is_sentence_stop(character: char) -> bool {
    matches!(as_key_symbol(character), '.')
        || matches!(
            ascii_form(character),
            Some(',' | '.' | '!' | '?' | ')' | ']' | '}' | '"' | '\'')
        )
}

fn ascii_form(character: char) -> Option<char> {
    if character.is_ascii() {
        return Some(character);
    }
    let mut pieces = character.nfkd().filter(|piece| !is_ignorable(*piece));
    match (pieces.next(), pieces.next()) {
        (Some(piece), None) if piece.is_ascii() => Some(piece),
        _ => None,
    }
}

fn next_word_reads_as_prose(rest: &str) -> bool {
    let mut characters = rest.trim_start().chars();
    let Some(first) = characters.next() else {
        return true;
    };
    if !first.is_alphabetic() {
        return false;
    }
    let mut letters = 1_usize;
    let mut closing = 0_usize;
    for character in characters {
        if character.is_whitespace() {
            return true;
        }
        if closing == 0 && character.is_alphabetic() && !character.is_uppercase() {
            letters = letters.saturating_add(1);
        } else if closes_a_word(character) {
            closing = closing.saturating_add(1);
        } else {
            return false;
        }
        if letters > LONGEST_PROSE_WORD || closing > LONGEST_CLOSING_RUN {
            return false;
        }
    }
    true
}

fn closes_a_word(character: char) -> bool {
    matches!(
        Punctuation::of(character),
        Some(Punctuation::Unspaced | Punctuation::Stop)
    )
}
