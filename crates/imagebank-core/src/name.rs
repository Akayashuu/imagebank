use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::confusables::casefold;
use unicode_script::{Script, UnicodeScript};
use unicode_security::{GeneralSecurityProfile, RestrictionLevel, RestrictionLevelDetection};

const SLUG_MAX_CHARS: usize = 64;
const ENTRY_NAME_MAX_CHARS: usize = 200;
const DECLARED_ACTOR_PREFIX_CHARS: usize = "agent:declared:".len();
const ACTOR_MAX_CHARS: usize = DECLARED_ACTOR_PREFIX_CHARS + SLUG_MAX_CHARS;

/// What kind of name a piece of text was meant to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// A project, collection, generator name or a tag.
    Slug,
    /// The name of an entry inside its collection.
    EntryName,
    /// The label of whoever made a change.
    Actor,
}

impl NameKind {
    fn max_chars(self) -> usize {
        match self {
            Self::Slug => SLUG_MAX_CHARS,
            Self::EntryName => ENTRY_NAME_MAX_CHARS,
            Self::Actor => ACTOR_MAX_CHARS,
        }
    }
}

impl fmt::Display for NameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Slug => "a name",
            Self::EntryName => "an entry name",
            Self::Actor => "an actor",
        })
    }
}

impl NameKind {
    fn rule(self) -> &'static str {
        match self {
            Self::Slug => "must start with a letter or a digit and hold only a-z, 0-9, '-', '_' and '.'",
            Self::EntryName => {
                "must hold no '/', no control character, no invisible format character and no space at either end"
            }
            Self::Actor => "must hold only visible ASCII characters",
        }
    }

    fn refused(self) -> InvalidName {
        InvalidName::Character {
            kind: self,
            rule: self.rule(),
        }
    }
}

/// Why a piece of text is not a valid name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidName {
    /// The text is empty.
    #[error("{kind} cannot be empty")]
    Empty {
        /// The kind of name that was expected.
        kind: NameKind,
    },
    /// The text holds more characters than the kind allows.
    #[error("{kind} holds at most {max} characters")]
    TooLong {
        /// The kind of name that was expected.
        kind: NameKind,
        /// The limit for that kind.
        max: usize,
    },
    /// The text is not valid UTF-8, so it has no name at all.
    #[error("{kind} is not valid UTF-8")]
    NotUtf8 {
        /// The kind of name that was expected.
        kind: NameKind,
    },
    /// The text holds a character the kind refuses.
    #[error("{kind} {rule}")]
    Character {
        /// The kind of name that was expected.
        kind: NameKind,
        /// The rule the text breaks.
        rule: &'static str,
    },
}

fn check(kind: NameKind, text: &str, allowed: impl Fn(usize, char) -> bool) -> Result<(), InvalidName> {
    if text.is_empty() {
        return Err(InvalidName::Empty { kind });
    }
    if text.chars().count() > kind.max_chars() {
        return Err(InvalidName::TooLong {
            kind,
            max: kind.max_chars(),
        });
    }
    match text
        .chars()
        .enumerate()
        .find(|&(position, character)| !allowed(position, character))
    {
        Some(_) => Err(kind.refused()),
        None => Ok(()),
    }
}

/// A lowercase name people and agents type: projects, collections, generators and tags.
///
/// One to 64 characters among `a-z`, `0-9`, `-`, `_` and `.`, starting with a
/// letter or a digit.
///
/// ```
/// use imagebank_core::Slug;
///
/// # fn main() -> Result<(), imagebank_core::InvalidName> {
/// let project: Slug = "enderbot".parse()?;
/// assert_eq!(project.as_str(), "enderbot");
/// "Ender Bot".parse::<Slug>().unwrap_err();
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Slug(String);

impl Slug {
    /// Borrows the name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Turns free text into a slug: lowercased, every run of other characters becomes `-`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidName`] when nothing usable is left or the result is too long.
    pub fn normalize(text: &str) -> Result<Self, InvalidName> {
        let mut slug = String::with_capacity(text.len());
        for character in casefold(text).chars() {
            if is_slug_char(character) {
                slug.push(character);
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
        let trimmed = slug.trim_end_matches('-');
        trimmed.parse()
    }
}

fn is_slug_char(character: char) -> bool {
    character.is_ascii_lowercase() || character.is_ascii_digit() || matches!(character, '-' | '_' | '.')
}

impl FromStr for Slug {
    type Err = InvalidName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check(NameKind::Slug, text, |position, character| {
            if position == 0 {
                character.is_ascii_lowercase() || character.is_ascii_digit()
            } else {
                is_slug_char(character)
            }
        })?;
        Ok(Self(text.to_owned()))
    }
}

/// The name of an entry, unique inside its collection.
///
/// One to 200 characters, no `/`, no control character, no Unicode format
/// character (bidi overrides and isolates, zero width characters and the
/// other `Cf` characters), no surrounding whitespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EntryName(String);

impl EntryName {
    /// Borrows the name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

const FORMAT_CHARACTERS: [(char, char); 21] = [
    ('\u{00ad}', '\u{00ad}'),
    ('\u{0600}', '\u{0605}'),
    ('\u{061c}', '\u{061c}'),
    ('\u{06dd}', '\u{06dd}'),
    ('\u{070f}', '\u{070f}'),
    ('\u{0890}', '\u{0891}'),
    ('\u{08e2}', '\u{08e2}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{2064}'),
    ('\u{2066}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0001}', '\u{e0001}'),
    ('\u{e0020}', '\u{e007f}'),
];

fn is_format_character(character: char) -> bool {
    FORMAT_CHARACTERS
        .iter()
        .any(|&(first, last)| (first..=last).contains(&character))
}

fn joins_letters(characters: &[char], position: usize, joiner: char) -> bool {
    let before = position
        .checked_sub(1)
        .and_then(|previous| characters.get(previous));
    let after = characters.get(position.saturating_add(1));
    matches!(joiner, '\u{200c}' | '\u{200d}')
        && matches!((before, after), (Some(&before), Some(&after)) if is_joinable(before) && is_joinable(after) && same_script(before, after))
}

fn letter_script(character: char) -> Option<Script> {
    let script = character.script();
    (!matches!(script, Script::Common | Script::Inherited)).then_some(script)
}

fn same_script(first: char, second: char) -> bool {
    letter_script(first) == letter_script(second)
}

fn restriction_violation(text: &str) -> Option<char> {
    let letters: Vec<char> = text
        .chars()
        .filter(|&character| letter_script(character).is_some())
        .collect();
    let letter_text: String = letters.iter().collect();
    if letter_text.as_str().detect_restriction_level() <= RestrictionLevel::HighlyRestrictive {
        return None;
    }
    let first_script = letters.first().copied().and_then(letter_script);
    letters
        .iter()
        .copied()
        .find(|&character| letter_script(character) != first_script)
        .or_else(|| {
            letters
                .iter()
                .copied()
                .find(|character| !character.identifier_allowed())
        })
}

static JOINABLE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{S}\p{Emoji}]$").ok());

fn is_joinable(character: char) -> bool {
    let mut buffer = [0; 4];
    !character.is_ascii()
        && JOINABLE
            .as_ref()
            .is_some_and(|pattern| pattern.is_match(character.encode_utf8(&mut buffer)))
}

impl FromStr for EntryName {
    type Err = InvalidName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let characters: Vec<char> = text.chars().collect();
        let refused = restriction_violation(text);
        check(NameKind::EntryName, text, |position, character| {
            character != '/'
                && !character.is_control()
                && Some(character) != refused
                && (!is_format_character(character) || joins_letters(&characters, position, character))
        })?;
        if text.trim() != text {
            return Err(NameKind::EntryName.refused());
        }
        Ok(Self(text.to_owned()))
    }
}

/// Who made a change: `owner`, `agent:claude`, `herrscher`, `api`.
///
/// One to 64 visible ASCII characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Actor(String);

impl Actor {
    /// Borrows the label as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Actor {
    type Err = InvalidName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check(NameKind::Actor, text, |_, character| character.is_ascii_graphic())?;
        Ok(Self(text.to_owned()))
    }
}

macro_rules! text_conversions {
    ($($name:ident),+) => {$(
        impl TryFrom<String> for $name {
            type Error = InvalidName;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                text.parse()
            }
        }

        impl From<$name> for String {
            fn from(name: $name) -> Self {
                name.0
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

text_conversions!(Slug, EntryName, Actor);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_refused_without_echoing_it() {
        let text = "a".repeat(10_240);
        let message = text.parse::<Slug>().unwrap_err().to_string();
        assert!(message.len() < 200, "{} bytes", message.len());
        assert!(!message.contains(&text));
    }

    #[test]
    fn a_refused_character_is_named_without_echoing_the_text() {
        let text = format!("{}E", "a".repeat(40));
        let message = text.parse::<Slug>().unwrap_err().to_string();
        assert!(!message.contains(&text), "{message}");
        assert!(message.contains("a-z, 0-9"), "{message}");
    }

    #[test]
    fn slugs_accept_dated_batch_names_and_refuse_spaces_and_capitals() {
        "2026-11-21-octopus-pet".parse::<Slug>().unwrap();
        "v1.2_final".parse::<Slug>().unwrap();
        for refused in [
            "",
            "-lead",
            "Upper",
            "with space",
            "slash/inside",
            &"a".repeat(65),
        ] {
            assert!(refused.parse::<Slug>().is_err(), "{refused}");
        }
    }

    #[test]
    fn normalize_turns_free_text_into_a_slug() {
        assert_eq!(
            Slug::normalize("Christmas Gifts!").unwrap().as_str(),
            "christmas-gifts"
        );
        assert_eq!(
            Slug::normalize("  Pets / Octopus  ").unwrap().as_str(),
            "pets-octopus"
        );
        Slug::normalize("!!!").unwrap_err();
    }

    #[test]
    fn entry_names_refuse_slashes_controls_and_padding() {
        "casino_a frame 01".parse::<EntryName>().unwrap();
        for refused in ["", "a/b", "tab\there", " padded", "padded "] {
            assert!(refused.parse::<EntryName>().is_err(), "{refused:?}");
        }
    }

    #[test]
    fn entry_names_refuse_unicode_format_characters() {
        for refused in [
            "gnp\u{202e}gpj.png",
            "pet\u{2066}x",
            "zero\u{200b}width",
            "bom\u{feff}name",
            "soft\u{00ad}hyphen",
            "word\u{2069}",
        ] {
            let error = refused.parse::<EntryName>().unwrap_err();
            assert!(matches!(error, InvalidName::Character { .. }), "{refused:?}");
        }
    }

    #[test]
    fn entry_names_keep_ordinary_unicode_letters() {
        "héros-été 猫".parse::<EntryName>().unwrap();
    }

    #[test]
    fn actors_are_visible_ascii_without_spaces() {
        "agent:claude".parse::<Actor>().unwrap();
        "two words".parse::<Actor>().unwrap_err();
    }

    #[test]
    fn a_declared_actor_with_the_longest_slug_fits_and_one_more_character_does_not() {
        let longest = format!("agent:declared:{}", "a".repeat(SLUG_MAX_CHARS));
        longest.parse::<Actor>().unwrap();
        format!("{longest}a").parse::<Actor>().unwrap_err();
    }

    #[test]
    fn entry_names_keep_joiners_between_letters_and_emoji() {
        for kept in [
            "family-\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "\u{067e}\u{06cc}\u{0634}\u{200c}\u{0646}\u{0647}\u{0627}\u{062f}",
            "\u{00e9}\u{200d}\u{00e8}",
        ] {
            kept.parse::<EntryName>().unwrap();
        }
    }

    #[test]
    fn entry_names_refuse_joiners_at_an_edge_or_next_to_a_space() {
        for refused in [
            "\u{200d}start",
            "end\u{200c}",
            "a\u{200d} b",
            "a \u{200c}b",
            "a\u{200d}\u{202e}b",
        ] {
            let error = refused.parse::<EntryName>().unwrap_err();
            assert!(matches!(error, InvalidName::Character { .. }), "{refused:?}");
        }
    }

    #[test]
    fn entry_names_refuse_joiners_next_to_ascii() {
        for refused in [
            "pay\u{200d}pal",
            "pay\u{200c}pal",
            "e\u{200d}\u{00e9}",
            "\u{00e9}\u{200d}e",
            "\u{00bf}\u{200d}\u{00e9}",
        ] {
            let error = refused.parse::<EntryName>().unwrap_err();
            assert!(matches!(error, InvalidName::Character { .. }), "{refused:?}");
        }
        "paypal".parse::<EntryName>().unwrap();
    }
}
