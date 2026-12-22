use crate::import::secrets::keyed::is_name_separator;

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
    fn of(digit: Option<u32>, folded: &str) -> Self {
        if digit.is_some() {
            Self::Other
        } else if folded.eq_ignore_ascii_case("e") {
            Self::LetterE
        } else if folded.eq_ignore_ascii_case("s") {
            Self::LetterS
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Lower,
    Upper,
    Other,
}

impl Shape {
    fn of(piece: char, folded: &str) -> Self {
        if piece.is_ascii_lowercase() {
            return Self::Lower;
        }
        if piece.is_ascii_uppercase() {
            return Self::Upper;
        }
        let mut letters = folded.chars();
        match (letters.next(), letters.next()) {
            (Some(letter), None) if letter.is_ascii_lowercase() && piece.is_lowercase() => Self::Lower,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SuffixPiece {
    step: Step,
    shape: Shape,
    separator: bool,
}

impl SuffixPiece {
    pub(super) fn of(piece: char, digit: Option<u32>, folded: &str) -> Self {
        Self {
            step: Step::of(digit, folded),
            shape: Shape::of(piece, folded),
            separator: is_name_separator(piece),
        }
    }

    pub(super) fn breaks_a_word(self) -> bool {
        !self.separator && self.shape != Shape::Lower
    }

    pub(super) fn breaking(self) -> Self {
        Self {
            shape: Shape::Other,
            ..self
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Previous {
    #[default]
    Start,
    Space,
    Separator,
    Capital,
    CapitalRun,
    Other,
}

impl Previous {
    fn after(self, piece: SuffixPiece) -> Self {
        if piece.separator {
            Self::Separator
        } else if piece.shape != Shape::Upper {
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
    lone_capital: bool,
}

impl SuffixMark {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn holds_a_secret(self) -> bool {
        self.marked || self.lone_capital || self.suffix == Suffix::Plural
    }

    fn holds_a_loose_secret(self) -> bool {
        self.holds_a_secret() || self.suffix == Suffix::OrdinaryPlural
    }

    pub(super) fn begin(&mut self, decoded: char) -> bool {
        if decoded.is_whitespace() {
            self.suffix = Suffix::None;
            self.lone_capital = false;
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
            && !self.lone_capital
            && self.previous.is_inside_a_word()
            && matches!(piece.step, Step::LetterE | Step::LetterS)
    }

    fn opens_with_an_s(self, piece: SuffixPiece) -> bool {
        self.opens_a_plural(piece) && piece.step == Step::LetterS
    }

    fn breaks_the_word(self, piece: SuffixPiece) -> bool {
        self.previous.is_inside_a_word() && !piece.separator && !self.continues_the_word(piece)
    }

    fn continues_the_word(self, piece: SuffixPiece) -> bool {
        match piece.shape {
            Shape::Lower => true,
            Shape::Upper => self.previous.is_a_capital(),
            Shape::Other => false,
        }
    }

    fn extends_a_capital_run(self, piece: SuffixPiece) -> bool {
        piece.shape == Shape::Upper && self.previous.is_a_capital()
    }

    fn ends_a_capital_run(self, piece: SuffixPiece) -> bool {
        piece.shape == Shape::Lower && self.previous == Previous::CapitalRun
    }

    fn leaves_a_lone_capital(self, piece: SuffixPiece, prefix: Prefix) -> bool {
        if piece.separator {
            return self.lone_capital;
        }
        if self.lone_capital || self.opens_with_an_s(piece) || !self.extends_a_capital_run(piece) {
            return false;
        }
        let ends_an_ordinary_word = piece.step == Step::LetterE && !prefix.is_strict();
        self.holds_a_loose_secret() || (prefix.is_loose() && !ends_an_ordinary_word)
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
        let lone_capital = self.leaves_a_lone_capital(piece, prefix);
        self.suffix = match (self.suffix, piece.step) {
            (Suffix::None, Step::LetterE) if opens && prefix.is_strict() => Suffix::PluralE,
            (Suffix::None, Step::LetterE) if opens && prefix.is_loose() => Suffix::OrdinaryPluralE,
            (Suffix::None, Step::LetterS) if opens && prefix.is_strict() => Suffix::Plural,
            (Suffix::None, Step::LetterS) if opens && prefix.is_loose() => Suffix::OrdinaryPlural,
            (Suffix::PluralE, Step::LetterS) => Suffix::Plural,
            (Suffix::OrdinaryPluralE, Step::LetterS) => Suffix::OrdinaryPlural,
            (Suffix::Plural | Suffix::OrdinaryPlural, _) if piece.separator => self.suffix,
            _ => Suffix::None,
        };
        self.lone_capital = lone_capital;
        self.previous = self.previous.after(piece);
    }
}
