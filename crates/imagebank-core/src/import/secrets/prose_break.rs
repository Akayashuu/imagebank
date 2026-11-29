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

pub(super) const PROSE_SECRET_WORDS: [&str; 8] = [
    "pass",
    "password",
    "passphrase",
    "secret",
    "token",
    "credential",
    "credentials",
    "authorization",
];

const LONGEST_PROSE_SECRET_WORD: usize = longest_word(&PROSE_SECRET_WORDS);

const fn longest_word(words: &[&str]) -> usize {
    let mut longest = 0;
    let mut rest = words;
    while let Some((word, tail)) = rest.split_first() {
        if word.len() > longest {
            longest = word.len();
        }
        rest = tail;
    }
    longest
}

const LONGEST_PROSE_WORD: usize = 64;

const LONGEST_CLOSING_RUN: usize = 8;

#[derive(Default)]
pub(super) struct ProseBreaks {
    start: usize,
    end: usize,
    ends_with_prose: bool,
    clause: ProseClause,
}

impl ProseBreaks {
    pub(super) fn ends_a_sentence(&mut self, text: &str, separator: usize, character: char) -> bool {
        match Punctuation::of(character) {
            None => false,
            Some(Punctuation::Unspaced) => {
                follows_a_bare_secret_word(text, separator)
                    && self
                        .clause
                        .reads_as_prose(text, separator.saturating_add(character.len_utf8()))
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
            && self.clause.reads_as_prose(text, self.end);
    }
}

#[derive(Default)]
struct ProseClause {
    measured_line: Option<(usize, usize)>,
    last_word_not_plain: Option<usize>,
}

impl ProseClause {
    fn reads_as_prose(&mut self, text: &str, after: usize) -> bool {
        let rest = text.get(after..).unwrap_or_default();
        let trimmed = rest.trim_start();
        let start = after.saturating_add(rest.len().saturating_sub(trimmed.len()));
        let Some(first_word_length) = plain_word_length(trimmed) else {
            return false;
        };
        self.measure_line(text, start);
        let first_word_end = start.saturating_add(first_word_length);
        self.last_word_not_plain
            .is_none_or(|word_start| word_start < first_word_end)
    }

    fn measure_line(&mut self, text: &str, start: usize) {
        if self
            .measured_line
            .is_some_and(|(from, line_end)| (from..=line_end).contains(&start))
        {
            return;
        }
        let rest = text.get(start..).unwrap_or_default();
        let line = rest
            .get(..rest.find(['\n', '\r']).unwrap_or(rest.len()))
            .unwrap_or_default();
        self.measured_line = Some((start, start.saturating_add(line.len())));
        self.last_word_not_plain = last_word_not_plain(line).map(|index| start.saturating_add(index));
    }
}

fn last_word_not_plain(line: &str) -> Option<usize> {
    let mut last = None;
    let mut position = 0;
    while let Some(word) = line
        .get(position..)
        .map(str::trim_start)
        .filter(|rest| !rest.is_empty())
    {
        let start = line.len().saturating_sub(word.len());
        let length = word_length(word);
        if plain_word_length(word) != Some(length) {
            last = Some(start);
        }
        position = start.saturating_add(length);
    }
    last
}

fn word_length(word: &str) -> usize {
    let mut previous = None;
    for (index, character) in word.char_indices() {
        if character.is_whitespace() || starts_a_word_after(previous, character) {
            return index;
        }
        previous = Some(character);
    }
    word.len()
}

fn starts_a_word_after(previous: Option<char>, character: char) -> bool {
    character.is_alphabetic() && previous.is_some_and(|before| UNSPACED_PROSE_PUNCTUATION.contains(&before))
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

fn plain_word_length(word: &str) -> Option<usize> {
    let mut characters = word.char_indices();
    let Some((_, first)) = characters.next() else {
        return Some(0);
    };
    if !first.is_alphabetic() {
        return None;
    }
    let mut letters = 1_usize;
    let mut closing = 0_usize;
    let mut previous = first;
    for (index, character) in characters {
        if character.is_whitespace() || starts_a_word_after(Some(previous), character) {
            return Some(index);
        }
        previous = character;
        if closing == 0 && character.is_alphabetic() && !character.is_uppercase() {
            letters = letters.saturating_add(1);
        } else if closes_a_word(character) {
            closing = closing.saturating_add(1);
        } else {
            return None;
        }
        if letters > LONGEST_PROSE_WORD || closing > LONGEST_CLOSING_RUN {
            return None;
        }
    }
    Some(word.len())
}

fn closes_a_word(character: char) -> bool {
    matches!(
        Punctuation::of(character),
        Some(Punctuation::Unspaced | Punctuation::Stop)
    )
}
