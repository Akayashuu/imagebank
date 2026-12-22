use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::error::InvalidInput;
use crate::listing::JournalField;
use crate::name::Slug;

/// Where an entry stands in review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Nobody has judged it yet.
    #[default]
    Unreviewed,
    /// Good enough to ship or build on.
    Keep,
    /// Worth a second look.
    Maybe,
    /// Not to be used.
    Reject,
}

impl Status {
    /// Every status, in review order.
    pub const ALL: [Self; 4] = [Self::Unreviewed, Self::Keep, Self::Maybe, Self::Reject];

    /// The status as stored and typed.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreviewed => "unreviewed",
            Self::Keep => "keep",
            Self::Maybe => "maybe",
            Self::Reject => "reject",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Status {
    type Err = InvalidInput;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == text)
            .ok_or(InvalidInput::Status)
    }
}

/// A rating from 0 to 5, where 0 means not rated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "u8")]
pub struct Rating(u8);

impl Rating {
    const MAX: u8 = 5;

    /// The rating as a number.
    pub fn get(self) -> u8 {
        self.0
    }
}

impl TryFrom<i64> for Rating {
    type Error = InvalidInput;

    fn try_from(rating: i64) -> Result<Self, Self::Error> {
        u8::try_from(rating)
            .ok()
            .filter(|&value| value <= Self::MAX)
            .map(Self)
            .ok_or(InvalidInput::Rating { rating })
    }
}

impl From<Rating> for u8 {
    fn from(rating: Rating) -> Self {
        rating.0
    }
}

impl FromStr for Rating {
    type Err = InvalidInput;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let rating = text.parse::<i64>().ok().ok_or(InvalidInput::RatingText)?;
        Self::try_from(rating)
    }
}

impl fmt::Display for Rating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The most tags one change adds and removes together.
pub const MAX_TAGS_PER_CHANGE: usize = 256;

/// The most tags one entry holds.
pub const MAX_TAGS_PER_ENTRY: usize = 1024;

/// The most bytes a note holds.
pub const MAX_NOTE_BYTES: usize = 64 * 1024;

/// What people and agents think of an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Annotation {
    /// Where it stands in review.
    pub status: Status,
    /// 0 to 5, 0 when not rated.
    pub rating: Rating,
    /// Free text, empty when none.
    pub note: String,
    /// Lowercase tags, sorted.
    pub tags: Vec<Slug>,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// The fields of an annotation a change moves; the others stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnnotationChange {
    /// The new status.
    pub status: Option<Status>,
    /// The new rating.
    pub rating: Option<Rating>,
    /// The new note; an empty text clears it.
    pub note: Option<String>,
    /// The note to write only when the entry holds none; a note already there stays.
    pub note_if_empty: Option<String>,
    /// Tags to add.
    pub tags_add: Vec<Slug>,
    /// Tags to remove.
    pub tags_remove: Vec<Slug>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldChange {
    pub(crate) field: JournalField,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
}

impl FieldChange {
    fn moved(field: JournalField, before: &impl ToString, after: &impl ToString) -> Self {
        Self {
            field,
            before: Some(before.to_string()),
            after: Some(after.to_string()),
        }
    }
}

impl Annotation {
    pub(crate) fn fresh(at: Timestamp) -> Self {
        Self {
            status: Status::default(),
            rating: Rating::default(),
            note: String::new(),
            tags: Vec::new(),
            updated_at: at,
        }
    }

    pub(crate) fn check_tag_total(&self) -> Result<(), InvalidInput> {
        if self.tags.len() > MAX_TAGS_PER_ENTRY {
            return Err(InvalidInput::TooManyTagsOnEntry {
                count: self.tags.len(),
                max: MAX_TAGS_PER_ENTRY,
            });
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, change: &AnnotationChange, at: Timestamp) -> Vec<FieldChange> {
        let mut moved = Vec::new();
        if let Some(status) = change.status.filter(|&status| status != self.status) {
            moved.push(FieldChange::moved(JournalField::Status, &self.status, &status));
            self.status = status;
        }
        if let Some(rating) = change.rating.filter(|&rating| rating != self.rating) {
            moved.push(FieldChange::moved(JournalField::Rating, &self.rating, &rating));
            self.rating = rating;
        }
        if let Some(note) = change.note_over(&self.note).filter(|&note| *note != self.note) {
            moved.push(FieldChange::moved(JournalField::Note, &self.note, &note));
            self.note.clone_from(note);
        }
        let mut held: BTreeSet<Slug> = self.tags.iter().cloned().collect();
        for tag in &change.tags_remove {
            if held.remove(tag) {
                moved.push(FieldChange {
                    field: JournalField::Tag,
                    before: Some(tag.to_string()),
                    after: None,
                });
            }
        }
        for tag in &change.tags_add {
            if held.insert(tag.clone()) {
                moved.push(FieldChange {
                    field: JournalField::Tag,
                    before: None,
                    after: Some(tag.to_string()),
                });
            }
        }
        self.tags = held.into_iter().collect();
        if !moved.is_empty() {
            self.updated_at = at;
        }
        moved
    }
}

impl AnnotationChange {
    pub(crate) fn check_limits(&self) -> Result<(), InvalidInput> {
        let tags = self.tags_add.len().saturating_add(self.tags_remove.len());
        if tags > MAX_TAGS_PER_CHANGE {
            return Err(InvalidInput::TooManyTags {
                count: tags,
                max: MAX_TAGS_PER_CHANGE,
            });
        }
        match (&self.note, &self.note_if_empty) {
            (Some(_), Some(_)) => Err(InvalidInput::TwoNotes),
            (Some(note), None) | (None, Some(note)) if note.len() > MAX_NOTE_BYTES => {
                Err(InvalidInput::NoteTooLong {
                    bytes: note.len(),
                    max: MAX_NOTE_BYTES,
                })
            }
            _ => Ok(()),
        }
    }

    fn note_over(&self, held: &str) -> Option<&String> {
        self.note
            .as_ref()
            .or_else(|| self.note_if_empty.as_ref().filter(|_| held.is_empty()))
    }

    /// Whether the change moves nothing at all.
    pub fn is_empty(&self) -> bool {
        self.status.is_none()
            && self.rating.is_none()
            && self.note.is_none()
            && self.note_if_empty.is_none()
            && self.tags_add.is_empty()
            && self.tags_remove.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_that_is_not_one_of_four_is_refused_without_echoing_it() {
        let text = "k".repeat(10_240);
        let message = text.parse::<Status>().unwrap_err().to_string();
        assert!(message.len() < 200, "{} bytes", message.len());
        assert!(!message.contains(&text));
    }

    #[test]
    fn a_rating_that_is_not_a_number_is_refused_without_echoing_it() {
        let text = "9".repeat(10_240);
        let message = text.parse::<Rating>().unwrap_err().to_string();
        assert!(message.len() < 200, "{} bytes", message.len());
        assert!(!message.contains(&text));
    }

    #[test]
    fn ratings_stop_at_five() {
        assert_eq!(Rating::try_from(5).unwrap().get(), 5);
        Rating::try_from(6).unwrap_err();
        Rating::try_from(-1).unwrap_err();
        "x".parse::<Rating>().unwrap_err();
    }

    #[test]
    fn applying_a_change_journals_only_what_moves() {
        let mut annotation = Annotation::fresh(Timestamp::UNIX_EPOCH);
        let hero: Slug = "hero".parse().unwrap();
        let change = AnnotationChange {
            status: Some(Status::Keep),
            rating: Some(Rating::default()),
            tags_add: vec![hero.clone(), hero.clone()],
            ..AnnotationChange::default()
        };
        let moved = annotation.apply(&change, Timestamp::now());
        let fields: Vec<JournalField> = moved.iter().map(|field_change| field_change.field).collect();
        assert_eq!(fields, [JournalField::Status, JournalField::Tag]);
        assert_eq!(annotation.tags, [hero]);
        assert_eq!(annotation.apply(&change, Timestamp::now()), []);
    }

    #[test]
    fn a_change_refuses_unknown_fields() {
        let parsed = serde_json::from_str::<AnnotationChange>(r#"{"status":"keep","colour":"red"}"#);
        parsed.unwrap_err();
        let change: AnnotationChange =
            serde_json::from_str(r#"{"status":"keep","tags_add":["hero"]}"#).unwrap();
        assert_eq!(change.status, Some(Status::Keep));
        assert!(!change.is_empty());
    }

    #[test]
    fn a_rating_too_large_to_parse_is_refused_as_not_a_whole_number() {
        let error = "99999999999999999999".parse::<Rating>().unwrap_err();
        assert_eq!(error.to_string(), "a rating is a whole number from 0 to 5");
    }
}
