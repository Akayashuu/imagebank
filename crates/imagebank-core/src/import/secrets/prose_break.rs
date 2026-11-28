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

#[derive(Default)]
pub(super) struct ProseBreaks {
    run_start: usize,
    run_end: usize,
}

impl ProseBreaks {
    pub(super) fn ends_a_sentence(&mut self, text: &str, separator: usize, character: char) -> bool {
        let after_run = match Punctuation::of(character) {
            None => return false,
            Some(Punctuation::Unspaced) => text
                .get(separator.saturating_add(character.len_utf8())..)
                .unwrap_or_default(),
            Some(kind) => {
                let (start, end) = self.run_around(text, separator, kind);
                let rest = text.get(end..).unwrap_or_default();
                let spaced = kind != Punctuation::Dash || follows_whitespace(text, start);
                if !spaced || !rest.chars().next().is_none_or(char::is_whitespace) {
                    return false;
                }
                rest
            }
        };
        !opens_a_quote_on_its_line(after_run)
    }

    fn run_around(&mut self, text: &str, separator: usize, kind: Punctuation) -> (usize, usize) {
        if !(self.run_start..self.run_end).contains(&separator) {
            let run = text.get(separator..).unwrap_or_default();
            let rest = run.trim_start_matches(|character| Punctuation::of(character) == Some(kind));
            self.run_start = separator;
            self.run_end = separator.saturating_add(run.len().saturating_sub(rest.len()));
        }
        (self.run_start, self.run_end)
    }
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

fn opens_a_quote_on_its_line(rest: &str) -> bool {
    rest.chars()
        .find(|character| !character.is_whitespace() || matches!(character, '\n' | '\r'))
        .is_some_and(|character| matches!(character, '"' | '\''))
}
