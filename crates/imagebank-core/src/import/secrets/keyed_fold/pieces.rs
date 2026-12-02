use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization;

use super::suffix::SuffixPiece;
use crate::confusables::skeleton_of;
use crate::import::secrets::character_memo::CharacterMemo;
use crate::import::secrets::keyed::{is_ignorable, is_name_separator, is_unspaced_letter};

pub(super) struct FoldedPiece {
    pub(super) piece: char,
    pub(super) digit: Option<u32>,
    pub(super) skeleton: Box<str>,
    pub(super) suffix: SuffixPiece,
}

impl FoldedPiece {
    fn of(piece: char, unspaced: bool) -> Self {
        Self {
            piece,
            digit: decimal_value(piece),
            skeleton: piece_skeleton(piece).into(),
            suffix: SuffixPiece::of(piece, unspaced),
        }
    }

    pub(super) fn is_folded_away(&self) -> bool {
        is_name_separator(self.piece)
    }
}

pub(super) enum Pieces {
    Ascii(&'static [FoldedPiece]),
    Other(Rc<[FoldedPiece]>),
}

impl Pieces {
    pub(super) fn of(decoded: char) -> Self {
        let ascii = u8::try_from(decoded)
            .ok()
            .and_then(|byte| ASCII_PIECES.get(usize::from(byte)));
        match ascii {
            Some(pieces) => Self::Ascii(pieces),
            None => {
                Self::Other(FOLDED_PIECES.with_borrow_mut(|memo| memo.reading(decoded, folded_pieces_of)))
            }
        }
    }

    pub(super) fn as_slice(&self) -> &[FoldedPiece] {
        match self {
            Self::Ascii(pieces) => pieces,
            Self::Other(pieces) => pieces,
        }
    }
}

thread_local! {
    static FOLDED_PIECES: RefCell<CharacterMemo<Rc<[FoldedPiece]>>> = RefCell::new(CharacterMemo::new());
}

static ASCII_PIECES: LazyLock<Box<[Box<[FoldedPiece]>]>> = LazyLock::new(|| {
    (0..=127_u8)
        .map(|byte| pieces_of(char::from(byte)).collect())
        .collect()
});

fn folded_pieces_of(character: char) -> Rc<[FoldedPiece]> {
    pieces_of(character).collect()
}

fn pieces_of(character: char) -> impl Iterator<Item = FoldedPiece> {
    let unspaced_character = is_unspaced_letter(character);
    character
        .nfkd()
        .filter(|piece| !is_ignorable(*piece))
        .enumerate()
        .map(move |(index, piece)| {
            FoldedPiece::of(
                piece,
                is_unspaced_letter(piece) || (index == 0 && unspaced_character),
            )
        })
}

static ASCII_SKELETONS: LazyLock<Vec<String>> = LazyLock::new(|| {
    (0..=127_u8)
        .map(|byte| unmarked_skeleton(&char::from(byte).to_string()))
        .collect()
});

pub(super) fn piece_skeleton(piece: char) -> Cow<'static, str> {
    u8::try_from(piece)
        .ok()
        .and_then(|byte| ASCII_SKELETONS.get(usize::from(byte)))
        .map_or_else(
            || Cow::Owned(unmarked_skeleton(&piece.to_string())),
            |skeleton| Cow::Borrowed(skeleton.as_str()),
        )
}

pub(in crate::import::secrets) fn unmarked_skeleton(text: &str) -> String {
    skeleton_of(text)
        .chars()
        .filter(|piece| !is_ignorable(*piece))
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn leet_symbol(symbol: char) -> Option<(char, char)> {
    match symbol {
        '$' => Some(('s', 's')),
        '@' => Some(('a', 'e')),
        _ => None,
    }
}

pub(super) fn leet_letter(digit: u32, one: char) -> Option<char> {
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

pub(in crate::import::secrets) fn decimal_value(character: char) -> Option<u32> {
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
