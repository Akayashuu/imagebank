#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::iter;
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_security::skeleton;

use super::character_memo::CharacterMemo;
use super::keyed::{cover, is_ignorable, look_alike_symbol, redact_spans};
use super::reaching_shapes::{DISGUISABLE_SHAPES, replaced_range};
use super::{CREDENTIAL_SHAPES, REDACTED};

#[cfg(test)]
thread_local! {
    pub(super) static SKELETON_CALLS: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    static READINGS: RefCell<CharacterMemo<Reading>> = RefCell::new(CharacterMemo::new());
}

#[derive(Clone)]
enum Reading {
    Dropped,
    Ascii(Rc<str>),
    Verbatim,
}

struct TokenPattern {
    regex: Regex,
    accepts: fn(&str) -> bool,
}

impl TokenPattern {
    fn finds_as_written(&self, text: &str, searched: (usize, usize), span: (usize, usize)) -> bool {
        let next_end = text
            .get(searched.1..)
            .and_then(|rest| rest.chars().next())
            .map_or(searched.1, |next| searched.1.saturating_add(next.len_utf8()));
        text.get(..next_end)
            .and_then(|head| self.regex.captures_at(head, searched.0))
            .as_ref()
            .and_then(replaced_range)
            .is_some_and(|(start, end)| start == span.0 && end >= span.1)
    }
}

pub(super) struct DisguisedTokens {
    patterns: Vec<TokenPattern>,
}

impl DisguisedTokens {
    pub(super) fn compile() -> Self {
        let credential_tokens = CREDENTIAL_SHAPES
            .iter()
            .filter(|(_, replacement)| *replacement == REDACTED)
            .map(|(pattern, _)| {
                let accepts: fn(&str) -> bool = any_match;
                (*pattern, accepts)
            });
        let disguisable = DISGUISABLE_SHAPES
            .iter()
            .map(|shape| (shape.pattern, shape.accepts));
        let patterns = credential_tokens
            .chain(disguisable)
            .filter_map(|(pattern, accepts)| {
                Regex::new(pattern)
                    .ok()
                    .map(|regex| TokenPattern { regex, accepts })
            })
            .collect();
        Self { patterns }
    }

    pub(super) fn redact(&self, text: &str) -> Option<String> {
        if text.is_ascii() {
            return None;
        }
        let view = AsciiView::of(text);
        if view.anchors.is_empty() {
            return None;
        }
        let mut found: Vec<(usize, usize)> = self
            .patterns
            .iter()
            .flat_map(|pattern| {
                pattern
                    .regex
                    .captures_iter(&view.text)
                    .filter_map(|captures| Some((captures.get(0)?.range(), replaced_range(&captures)?)))
                    .filter(|(_, (start, end))| view.text.get(*start..*end).is_some_and(pattern.accepts))
                    .filter_map(|(whole, (start, end))| {
                        let span = view.original_span(start, end);
                        let as_written = text.get(span.0..span.1)? == view.text.get(start..end)?;
                        let searched = view.original_span(whole.start, whole.end);
                        let missed = !as_written || !pattern.finds_as_written(text, searched, span);
                        missed.then_some(span)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        found.sort_unstable();
        let mut spans = Vec::with_capacity(found.len());
        for span in found {
            cover(&mut spans, span);
        }
        redact_spans(text, &spans)
    }
}

struct Anchor {
    view_start: usize,
    original_start: usize,
    characters: usize,
    view_width: usize,
    original_width: usize,
}

impl Anchor {
    fn view_end(&self) -> usize {
        self.view_start
            .saturating_add(self.characters.saturating_mul(self.view_width))
    }

    fn original_end(&self) -> usize {
        self.original_start
            .saturating_add(self.characters.saturating_mul(self.original_width))
    }

    fn extends(
        &self,
        view_start: usize,
        original_start: usize,
        view_width: usize,
        original_width: usize,
    ) -> bool {
        self.view_end() == view_start
            && self.original_end() == original_start
            && self.view_width == view_width
            && self.original_width == original_width
    }

    fn original_of_characters(&self, characters: usize) -> usize {
        self.original_start
            .saturating_add(characters.saturating_mul(self.original_width))
    }
}

struct AsciiView {
    text: String,
    anchors: Vec<Anchor>,
}

impl AsciiView {
    fn of(original: &str) -> Self {
        let mut view = Self {
            text: String::with_capacity(original.len()),
            anchors: Vec::new(),
        };
        READINGS.with_borrow_mut(|readings| {
            for (original_start, character) in original.char_indices() {
                if character.is_ascii() {
                    view.text.push(character);
                    continue;
                }
                match readings.reading(character, reading_of) {
                    Reading::Dropped => view.anchor("", original_start, character),
                    Reading::Ascii(ascii) => view.anchor(&ascii, original_start, character),
                    Reading::Verbatim => view.text.push(character),
                }
            }
        });
        view
    }

    fn anchor(&mut self, ascii: &str, original_start: usize, character: char) {
        let view_start = self.text.len();
        self.text.push_str(ascii);
        let view_width = ascii.len();
        let original_width = character.len_utf8();
        if let Some(last) = self.anchors.last_mut()
            && last.extends(view_start, original_start, view_width, original_width)
        {
            last.characters = last.characters.saturating_add(1);
            return;
        }
        self.anchors.push(Anchor {
            view_start,
            original_start,
            characters: 1,
            view_width,
            original_width,
        });
    }

    fn original_span(&self, start: usize, end: usize) -> (usize, usize) {
        (self.original_start(start), self.original_end(end))
    }

    fn original_start(&self, position: usize) -> usize {
        let passed = self
            .anchors
            .partition_point(|anchor| anchor.view_end() <= position);
        match self.anchors.get(passed) {
            Some(anchor) if anchor.view_start <= position => {
                let into = position.saturating_sub(anchor.view_start);
                anchor.original_of_characters(into.checked_div(anchor.view_width).unwrap_or(0))
            }
            _ => self.verbatim(passed, position),
        }
    }

    fn original_end(&self, position: usize) -> usize {
        let passed = self
            .anchors
            .partition_point(|anchor| anchor.view_end() < position);
        match self.anchors.get(passed) {
            Some(anchor) if anchor.view_start < position => {
                let into = position.saturating_sub(anchor.view_start);
                anchor.original_of_characters(into.div_ceil(anchor.view_width.max(1)))
            }
            _ => self.verbatim(passed, position),
        }
    }

    fn verbatim(&self, passed: usize, position: usize) -> usize {
        passed
            .checked_sub(1)
            .and_then(|last| self.anchors.get(last))
            .map_or(position, |last| {
                position
                    .saturating_sub(last.view_end())
                    .saturating_add(last.original_end())
            })
    }
}

fn any_match(_: &str) -> bool {
    true
}

const PROLONGED_SOUND_MARK: char = '\u{30fc}';

static ASCII_LOOK_ALIKES: LazyLock<AsciiLookAlikes> = LazyLock::new(AsciiLookAlikes::build);

struct AsciiLookAlikes(HashMap<String, Vec<char>>);

impl AsciiLookAlikes {
    fn build() -> Self {
        let mut by_skeleton: HashMap<String, Vec<char>> = HashMap::new();
        for ascii in (b'!'..=b'~').map(char::from) {
            by_skeleton
                .entry(skeleton(ascii.encode_utf8(&mut [0; 4])).collect())
                .or_default()
                .push(ascii);
        }
        Self(by_skeleton)
    }

    fn reading_of(&self, character: char, prototype: &str) -> Option<String> {
        let Some(candidates) = self.0.get(prototype) else {
            return prototype.is_ascii().then(|| prototype.to_owned());
        };
        candidates
            .iter()
            .find(|candidate| same_class(**candidate, character))
            .or_else(|| {
                candidates
                    .iter()
                    .find(|candidate| prototype.chars().eq([**candidate]))
            })
            .or_else(|| candidates.first())
            .map(char::to_string)
    }
}

fn same_class(ascii: char, character: char) -> bool {
    (character.is_uppercase() && ascii.is_ascii_uppercase())
        || (character.is_numeric() && ascii.is_ascii_digit())
}

fn reading_of(character: char) -> Reading {
    if is_ignorable(character) {
        return Reading::Dropped;
    }
    ascii_fold(character).map_or(Reading::Verbatim, |ascii| Reading::Ascii(Rc::from(ascii)))
}

fn ascii_fold(character: char) -> Option<String> {
    #[cfg(test)]
    SKELETON_CALLS.with(|calls| calls.set(calls.get().saturating_add(1)));
    let symbol = look_alike_symbol(character);
    if symbol != character {
        return Some(String::from(symbol));
    }
    let compatible: String = iter::once(character)
        .nfkc()
        .filter(|piece| !is_ignorable(*piece))
        .collect();
    if !compatible.is_empty() && compatible.is_ascii() {
        return Some(compatible);
    }
    let prototype: String = skeleton(character.encode_utf8(&mut [0; 4]))
        .filter(|piece| !is_ignorable(*piece))
        .collect();
    if prototype.is_empty() {
        return None;
    }
    if prototype.chars().all(|piece| piece == PROLONGED_SOUND_MARK) {
        return Some(String::from('-'));
    }
    ASCII_LOOK_ALIKES.reading_of(character, &prototype)
}
