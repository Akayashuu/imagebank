use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

const SLUG_MAX_CHARS: usize = 64;
const ENTRY_NAME_MAX_CHARS: usize = 200;
const ACTOR_MAX_CHARS: usize = 64;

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
    #[error("{kind} holds at most {max} characters, `{text}` is longer")]
    TooLong {
        /// The kind of name that was expected.
        kind: NameKind,
        /// The limit for that kind.
        max: usize,
        /// The refused text.
        text: String,
    },
    /// The text is not valid UTF-8, so it has no name at all.
    #[error("{kind} is not valid UTF-8")]
    NotUtf8 {
        /// The kind of name that was expected.
        kind: NameKind,
    },
    /// The text holds a character the kind refuses.
    #[error("{kind} cannot hold {character:?}, in `{text}`")]
    Character {
        /// The kind of name that was expected.
        kind: NameKind,
        /// The first refused character.
        character: char,
        /// The refused text.
        text: String,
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
            text: text.to_owned(),
        });
    }
    match text
        .chars()
        .enumerate()
        .find(|&(position, character)| !allowed(position, character))
    {
        Some((_, character)) => Err(InvalidName::Character {
            kind,
            character,
            text: text.to_owned(),
        }),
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
        for character in text.chars().flat_map(char::to_lowercase) {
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
/// One to 200 characters, no `/`, no control character, no surrounding
/// whitespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EntryName(String);

impl EntryName {
    /// Borrows the name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for EntryName {
    type Err = InvalidName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check(NameKind::EntryName, text, |_, character| {
            character != '/' && !character.is_control()
        })?;
        if text.trim() != text {
            return Err(InvalidName::Character {
                kind: NameKind::EntryName,
                character: ' ',
                text: text.to_owned(),
            });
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
    fn actors_are_visible_ascii_without_spaces() {
        "agent:claude".parse::<Actor>().unwrap();
        "two words".parse::<Actor>().unwrap_err();
    }
}
