use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::annotation::{Rating, Status};
use crate::author::Door;
use crate::entry::{Entry, EntryId};
use crate::error::InvalidInput;
use crate::name::{Actor, Slug};

/// The largest page a search returns.
pub const MAX_PAGE: u32 = 500;

/// The most statuses, and the most tags, one search takes.
pub const MAX_FILTER_VALUES: usize = 64;

/// The page a search returns when it gives no limit.
pub const DEFAULT_PAGE: u32 = 100;

/// Filters of a search; every filter given must hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// Only this project.
    pub project: Option<Slug>,
    /// Only this collection of [`SearchQuery::project`].
    pub collection: Option<Slug>,
    /// Only these statuses; empty means any.
    pub statuses: Vec<Status>,
    /// Only entries carrying every one of these tags.
    pub tags: Vec<Slug>,
    /// Only entries rated at least this.
    pub min_rating: Option<Rating>,
    /// Only this generator.
    pub generator: Option<Slug>,
    /// Only this seed.
    pub seed: Option<i64>,
    /// Text found, ignoring case, in the name, prompt, negative or note.
    pub text: Option<String>,
    /// At most this many entries, 1 to [`MAX_PAGE`].
    pub limit: u32,
    /// Skip this many entries first.
    pub offset: u32,
    /// Continue after the entry this cursor marks, the [`SearchPage::next`] of the previous page.
    pub after: Option<Cursor>,
}

impl SearchQuery {
    pub(crate) fn check_filter_counts(&self) -> Result<(), InvalidInput> {
        for (what, count) in [("statuses", self.statuses.len()), ("tags", self.tags.len())] {
            if count > MAX_FILTER_VALUES {
                return Err(InvalidInput::TooManyFilters {
                    what,
                    count,
                    max: MAX_FILTER_VALUES,
                });
            }
        }
        Ok(())
    }
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            project: None,
            collection: None,
            statuses: Vec::new(),
            tags: Vec::new(),
            min_rating: None,
            generator: None,
            seed: None,
            text: None,
            limit: DEFAULT_PAGE,
            offset: 0,
            after: None,
        }
    }
}

/// The position of an entry in a search, to continue the search after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// When the entry was created.
    pub created_at: Timestamp,
    /// The entry.
    pub id: EntryId,
}

impl fmt::Display for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.created_at.as_millisecond(), self.id)
    }
}

impl FromStr for Cursor {
    type Err = InvalidInput;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (millis, id) = text.split_once('.').ok_or(InvalidInput::Cursor)?;
        if !is_canonical_digits(millis) || !is_canonical_digits(id) {
            return Err(InvalidInput::Cursor);
        }
        let created_at = millis
            .parse::<i64>()
            .ok()
            .and_then(|millis| Timestamp::from_millisecond(millis).ok())
            .ok_or(InvalidInput::Cursor)?;
        let id = id.parse::<EntryId>().ok().ok_or(InvalidInput::Cursor)?;
        Ok(Self { created_at, id })
    }
}

fn is_canonical_digits(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

impl Serialize for Cursor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// One page of a search, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchPage {
    /// The entries of this page.
    pub entries: Vec<Entry>,
    /// How many entries match in all pages, counted only for a first page (no [`SearchQuery::after`]).
    pub total: Option<u64>,
    /// Where the next page starts, when another entry follows this page; pass it as [`SearchQuery::after`].
    pub next: Option<Cursor>,
}

/// A project with its counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectSummary {
    /// Its name.
    pub name: Slug,
    /// What it is about.
    pub description: String,
    /// When it was created.
    pub created_at: Timestamp,
    /// How many collections it holds.
    pub collections: u64,
    /// How many entries its collections hold.
    pub entries: u64,
}

/// A project with its counts and its collections, newest name first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectCollections {
    /// The project and its counts.
    #[serde(flatten)]
    pub project: ProjectSummary,
    /// Its collections.
    pub collections: Vec<CollectionSummary>,
}

/// A collection with its count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CollectionSummary {
    /// Its project.
    pub project: Slug,
    /// Its name.
    pub name: Slug,
    /// What the batch was for.
    pub purpose: String,
    /// Everything else known of the batch.
    pub metadata: Map<String, Value>,
    /// When it was created.
    pub created_at: Timestamp,
    /// How many entries it holds.
    pub entries: u64,
}

/// Which part of an entry a journal row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JournalField {
    /// The entry was added.
    Added,
    /// The status moved.
    Status,
    /// The rating moved.
    Rating,
    /// The note moved.
    Note,
    /// A tag was added or removed.
    Tag,
}

impl JournalField {
    const ALL: [Self; 5] = [Self::Added, Self::Status, Self::Rating, Self::Note, Self::Tag];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Status => "status",
            Self::Rating => "rating",
            Self::Note => "note",
            Self::Tag => "tag",
        }
    }

    pub(crate) fn parse_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.as_str() == text)
    }
}

impl fmt::Display for JournalField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One change to an entry, who made it and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalRow {
    /// When.
    pub at: Timestamp,
    /// Who.
    pub actor: Actor,
    /// Through which door, absent when the row was written without one.
    pub via: Option<Door>,
    /// What.
    pub field: JournalField,
    /// The value before, absent for an addition.
    pub before: Option<String>,
    /// The value after, absent for a removal.
    pub after: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::Cursor;

    #[test]
    fn a_canonical_cursor_reads_back_as_the_same_text() {
        for text in ["0.1", "1795695318810.1"] {
            let cursor = Cursor::from_str(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(cursor.to_string(), text);
        }
    }

    #[test]
    fn a_non_canonical_or_signed_cursor_is_refused() {
        for text in [
            "+1795695318810.1",
            "1795695318810.+1",
            "01795695318810.1",
            "1795695318810.01",
            "-0.1",
            "-1.1",
            "-1795695318810.9",
            "1795695318810.-1",
            "--1.1",
            "+.1",
            "1795695318810.",
            ".1",
            "1795695318810",
            "",
            " 1795695318810.1",
            "1795695318810.1 ",
            "1795695318810.0",
            "1795695318810.1.2",
            "99999999999999999999.1",
        ] {
            assert!(Cursor::from_str(text).is_err(), "{text:?} must be refused");
        }
    }

    #[test]
    fn a_refused_cursor_message_does_not_echo_the_input() {
        let text = "1700000000000.5".repeat(700);
        let message = Cursor::from_str(&text).unwrap_err().to_string();
        assert!(message.len() < 200, "{} bytes", message.len());
        assert!(!message.contains(&text));
        assert!(!message.contains("1700000000000"));
    }
}
