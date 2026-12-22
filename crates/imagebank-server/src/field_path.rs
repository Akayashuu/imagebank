use std::error::Error as StdError;
use std::fmt;

use serde_path_to_error::{Path, Segment};

const PUBLISHED_FIELDS: [&str; 20] = [
    "project",
    "collection",
    "name",
    "description",
    "source_path",
    "generation",
    "generator",
    "model",
    "prompt",
    "negative",
    "seed",
    "size",
    "options",
    "annotation",
    "status",
    "rating",
    "note",
    "note_if_empty",
    "tags_add",
    "tags_remove",
];

#[derive(Debug, Default)]
pub(crate) struct FieldPath(String);

impl FieldPath {
    pub(crate) fn blamed_by(error: &(dyn StdError + 'static)) -> Self {
        let mut current = Some(error);
        while let Some(cause) = current {
            if let Some(tracked) = cause.downcast_ref::<serde_path_to_error::Error<serde_json::Error>>() {
                return Self::published(tracked.path());
            }
            current = cause.source();
        }
        Self::default()
    }

    fn published(path: &Path) -> Self {
        let mut shown = String::new();
        for segment in path {
            match segment {
                Segment::Map { key } if PUBLISHED_FIELDS.contains(&key.as_str()) => {
                    if !shown.is_empty() {
                        shown.push('.');
                    }
                    shown.push_str(key);
                }
                Segment::Seq { index } if !shown.is_empty() => {
                    shown.push('[');
                    shown.push_str(&index.to_string());
                    shown.push(']');
                }
                Segment::Map { .. } | Segment::Seq { .. } | Segment::Enum { .. } | Segment::Unknown => break,
            }
        }
        Self(shown)
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return Ok(());
        }
        write!(f, " at `{}`", self.0)
    }
}
