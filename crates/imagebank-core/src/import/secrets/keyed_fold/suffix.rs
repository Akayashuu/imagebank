use super::decimal_value;
use crate::import::secrets::keyed::is_unspaced_letter;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Suffix {
    #[default]
    None,
    Digits,
    PluralE,
    Plural,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Digit,
    LetterE,
    LetterS,
    Other,
}

impl Step {
    fn of(decoded: char) -> Self {
        if decimal_value(decoded).is_some() {
            return Self::Digit;
        }
        match decoded {
            'e' | 'E' => Self::LetterE,
            's' | 'S' => Self::LetterS,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Previous {
    #[default]
    Other,
    Space,
    LowercaseOrDigit,
    UnspacedLetter,
}

impl Previous {
    fn of(raw: char, decoded: char, step: Step) -> Self {
        if is_unspaced_letter(decoded) {
            Self::UnspacedLetter
        } else if raw.is_lowercase() || step == Step::Digit {
            Self::LowercaseOrDigit
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SuffixMark {
    suffix: Suffix,
    marked: bool,
    previous: Previous,
}

impl SuffixMark {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn holds_a_secret(self) -> bool {
        self.marked || self.ends_a_suffix()
    }

    fn ends_a_suffix(self) -> bool {
        matches!(self.suffix, Suffix::Digits | Suffix::Plural)
    }

    pub(super) fn begin(&mut self, decoded: char) -> bool {
        if decoded.is_whitespace() {
            self.marked |= self.ends_a_suffix();
            self.suffix = Suffix::None;
            self.previous = Previous::Space;
            return false;
        }
        if self.previous == Previous::Space {
            self.marked = false;
        }
        true
    }

    pub(super) fn needs_the_prefix(self, raw: char, decoded: char) -> bool {
        let starts_a_suffix = self.suffix == Suffix::None
            && self.previous != Previous::Space
            && Step::of(decoded) != Step::Other;
        let starts_a_glued_word = (self.starts_a_camel_word(raw) || self.starts_an_unspaced_word(decoded))
            && !self.holds_a_secret();
        starts_a_suffix || starts_a_glued_word
    }

    fn starts_a_camel_word(self, raw: char) -> bool {
        raw.is_uppercase() && self.previous == Previous::LowercaseOrDigit
    }

    fn starts_an_unspaced_word(self, decoded: char) -> bool {
        !matches!(self.previous, Previous::Space | Previous::UnspacedLetter) && is_unspaced_letter(decoded)
    }

    pub(super) fn push(&mut self, raw: char, decoded: char, prefix_names_a_secret: bool) {
        if (self.starts_a_camel_word(raw) || self.starts_an_unspaced_word(decoded))
            && (self.holds_a_secret() || prefix_names_a_secret)
        {
            self.marked = true;
        }
        let step = Step::of(decoded);
        let started =
            self.suffix == Suffix::None && self.previous != Previous::Space && prefix_names_a_secret;
        self.suffix = match (self.suffix, step) {
            (Suffix::None, Step::Digit) if started => Suffix::Digits,
            (Suffix::None, Step::LetterE) if started => Suffix::PluralE,
            (Suffix::None, Step::LetterS) if started => Suffix::Plural,
            (Suffix::Digits | Suffix::Plural, Step::Digit) => Suffix::Digits,
            (Suffix::Digits, Step::LetterE) => Suffix::PluralE,
            (Suffix::Digits | Suffix::PluralE, Step::LetterS) => Suffix::Plural,
            (Suffix::Digits | Suffix::Plural, Step::Other) => {
                self.marked |= !decoded.is_alphabetic();
                Suffix::None
            }
            _ => Suffix::None,
        };
        self.previous = Previous::of(raw, decoded, step);
    }
}
