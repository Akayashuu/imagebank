use std::cell::RefCell;
use std::rc::Rc;
use std::slice;

use unicode_normalization::UnicodeNormalization;

use super::{decimal_value, leet_symbol, piece_skeleton};
use crate::import::secrets::character_memo::CharacterMemo;
use crate::import::secrets::keyed::{is_ignorable, is_name_separator, is_unspaced_letter};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Suffix {
    #[default]
    None,
    PluralE,
    Plural,
    OrdinaryPluralE,
    OrdinaryPlural,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    LetterE,
    LetterS,
    Other,
}

impl Step {
    fn of(piece: char) -> Self {
        if decimal_value(piece).is_some() {
            return Self::Other;
        }
        let skeleton = piece_skeleton(piece);
        if skeleton.eq_ignore_ascii_case("e") {
            Self::LetterE
        } else if skeleton.eq_ignore_ascii_case("s") {
            Self::LetterS
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Upper,
    Lower,
    Uncased,
}

impl Case {
    fn of(piece: char) -> Self {
        if piece.is_uppercase() {
            Self::Upper
        } else if piece.is_lowercase() {
            Self::Lower
        } else {
            Self::Uncased
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SuffixPiece {
    step: Step,
    case: Case,
    unspaced: bool,
    separator: bool,
    leet: bool,
}

impl SuffixPiece {
    fn of(piece: char, unspaced: bool) -> Self {
        Self {
            step: Step::of(piece),
            case: Case::of(piece),
            unspaced,
            separator: is_name_separator(piece),
            leet: leet_symbol(piece).is_some(),
        }
    }
}

pub(super) enum SuffixPieces {
    One(SuffixPiece),
    Many(Rc<[SuffixPiece]>),
}

impl SuffixPieces {
    pub(super) fn of(decoded: char) -> Self {
        if decoded.is_ascii() {
            return Self::One(SuffixPiece::of(decoded, false));
        }
        Self::Many(SUFFIX_PIECES.with_borrow_mut(|memo| memo.reading(decoded, folded_suffix_pieces)))
    }

    pub(super) fn as_slice(&self) -> &[SuffixPiece] {
        match self {
            Self::One(piece) => slice::from_ref(piece),
            Self::Many(pieces) => pieces,
        }
    }
}

thread_local! {
    static SUFFIX_PIECES: RefCell<CharacterMemo<Rc<[SuffixPiece]>>> = RefCell::new(CharacterMemo::new());
}

fn folded_suffix_pieces(character: char) -> Rc<[SuffixPiece]> {
    let unspaced_character = is_unspaced_letter(character);
    character
        .nfkd()
        .filter(|piece| !is_ignorable(*piece))
        .enumerate()
        .map(|(index, piece)| {
            SuffixPiece::of(
                piece,
                is_unspaced_letter(piece) || (index == 0 && unspaced_character),
            )
        })
        .collect()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Previous {
    #[default]
    Start,
    Space,
    Separator,
    UnspacedLetter,
    Capital,
    CapitalRun,
    Other,
}

impl Previous {
    fn after(self, piece: SuffixPiece) -> Self {
        if piece.separator {
            Self::Separator
        } else if piece.unspaced {
            Self::UnspacedLetter
        } else if piece.case != Case::Upper {
            Self::Other
        } else if self.is_a_capital() {
            Self::CapitalRun
        } else {
            Self::Capital
        }
    }

    fn is_a_capital(self) -> bool {
        matches!(self, Self::Capital | Self::CapitalRun)
    }

    fn is_inside_a_word(self) -> bool {
        !matches!(self, Self::Start | Self::Space | Self::Separator)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Prefix {
    #[default]
    None,
    Loose,
    Strict,
}

impl Prefix {
    fn is_loose(self) -> bool {
        self != Self::None
    }

    fn is_strict(self) -> bool {
        self == Self::Strict
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SuffixMark {
    suffix: Suffix,
    marked: bool,
    previous: Previous,
    capital_run_prefix: bool,
}

impl SuffixMark {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn holds_a_secret(self) -> bool {
        self.marked || self.suffix == Suffix::Plural
    }

    fn holds_a_loose_secret(self) -> bool {
        self.holds_a_secret() || self.suffix == Suffix::OrdinaryPlural
    }

    pub(super) fn begin(&mut self, decoded: char) -> bool {
        if decoded.is_whitespace() {
            self.suffix = Suffix::None;
            self.previous = Previous::Space;
            return false;
        }
        if self.previous == Previous::Space {
            self.marked = false;
        }
        true
    }

    pub(super) fn needs_the_prefix(self, piece: SuffixPiece) -> bool {
        let reads_on = self.breaks_the_word(piece) || self.extends_a_capital_run(piece);
        self.opens_a_plural(piece) || (reads_on && !self.holds_a_loose_secret())
    }

    fn opens_a_plural(self, piece: SuffixPiece) -> bool {
        self.suffix == Suffix::None
            && self.previous.is_inside_a_word()
            && matches!(piece.step, Step::LetterE | Step::LetterS)
    }

    fn breaks_the_word(self, piece: SuffixPiece) -> bool {
        self.previous.is_inside_a_word() && !piece.separator && !self.continues_the_word(piece)
    }

    fn continues_the_word(self, piece: SuffixPiece) -> bool {
        if piece.unspaced {
            return self.previous == Previous::UnspacedLetter;
        }
        if piece.leet {
            return true;
        }
        match piece.case {
            Case::Lower => true,
            Case::Upper => self.previous.is_a_capital(),
            Case::Uncased => false,
        }
    }

    fn extends_a_capital_run(self, piece: SuffixPiece) -> bool {
        piece.case == Case::Upper && self.previous.is_a_capital()
    }

    fn ends_a_capital_run(self, piece: SuffixPiece) -> bool {
        piece.case == Case::Lower && self.previous == Previous::CapitalRun
    }

    pub(super) fn push(&mut self, piece: SuffixPiece, prefix: Prefix) {
        let follows_a_secret = self.holds_a_loose_secret() || prefix.is_loose();
        if self.breaks_the_word(piece) && follows_a_secret {
            self.marked = true;
        }
        if self.ends_a_capital_run(piece) && self.capital_run_prefix {
            self.marked = true;
        }
        if self.extends_a_capital_run(piece) {
            self.capital_run_prefix = follows_a_secret;
        }
        let opens = self.opens_a_plural(piece);
        self.suffix = match (self.suffix, piece.step) {
            (Suffix::None, Step::LetterE) if opens && prefix.is_strict() => Suffix::PluralE,
            (Suffix::None, Step::LetterE) if opens && prefix.is_loose() => Suffix::OrdinaryPluralE,
            (Suffix::None, Step::LetterS) if opens && prefix.is_strict() => Suffix::Plural,
            (Suffix::None, Step::LetterS) if opens && prefix.is_loose() => Suffix::OrdinaryPlural,
            (Suffix::PluralE, Step::LetterS) => Suffix::Plural,
            (Suffix::OrdinaryPluralE, Step::LetterS) => Suffix::OrdinaryPlural,
            _ => Suffix::None,
        };
        self.previous = self.previous.after(piece);
    }
}
