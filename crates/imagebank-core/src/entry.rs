use std::ffi::OsStr;
use std::fmt;
use std::path::{Component, Path};
use std::str::FromStr;
use std::sync::Arc;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::annotation::{Annotation, AnnotationChange};
use crate::error::InvalidInput;
use crate::image::ImageInfo;
use crate::import::secrets::{self, Redaction};
use crate::name::{EntryName, InvalidName, Slug};
use crate::text::{MAX_PROMPT_BYTES, MAX_SOURCE_PATH_BYTES, check_options, check_text};

/// The number that identifies an entry in the bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntryId(i64);

impl EntryId {
    /// The id as stored.
    pub fn get(self) -> i64 {
        self.0
    }

    pub(crate) fn from_row(id: i64) -> Self {
        Self(id)
    }
}

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Why a piece of text is not an [`EntryId`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{text}` is not an entry id: a positive number is expected")]
pub struct InvalidEntryId {
    /// The refused text.
    pub text: String,
}

impl FromStr for EntryId {
    type Err = InvalidEntryId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse::<i64>()
            .ok()
            .filter(|&id| id > 0)
            .map(Self)
            .ok_or_else(|| InvalidEntryId {
                text: text.to_owned(),
            })
    }
}

/// How the bytes of an entry reached the bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Taken from a generator's output as it was produced.
    Captured,
    /// Sent by a person or an agent.
    Uploaded,
    /// Copied from a folder of existing batches.
    Imported,
}

impl Origin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Captured => "captured",
            Self::Uploaded => "uploaded",
            Self::Imported => "imported",
        }
    }

    pub(crate) fn parse_stored(text: &str) -> Option<Self> {
        [Self::Captured, Self::Uploaded, Self::Imported]
            .into_iter()
            .find(|origin| origin.as_str() == text)
    }
}

/// How an image was made: the generator and the parameters it received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generation {
    /// The generator's name, `pixellab` for example.
    pub generator: Slug,
    /// The model or endpoint inside the generator.
    #[serde(default)]
    pub model: Option<String>,
    /// The text the image was asked from.
    #[serde(default)]
    pub prompt: Option<String>,
    /// What the image was asked not to show.
    #[serde(default)]
    pub negative: Option<String>,
    /// The seed, to make it again.
    #[serde(default)]
    pub seed: Option<i64>,
    /// The requested size in pixels.
    #[serde(default)]
    pub size: Option<u32>,
    /// Every other parameter, kept verbatim.
    #[serde(default)]
    pub options: Arc<Map<String, Value>>,
}

impl Generation {
    /// A record naming only its generator.
    pub fn by(generator: Slug) -> Self {
        Self {
            generator,
            model: None,
            prompt: None,
            negative: None,
            seed: None,
            size: None,
            options: Arc::new(Map::new()),
        }
    }

    pub(crate) fn scrubbed(&self, redaction: &mut Redaction) -> Self {
        let mut clean = self.clone();
        clean.model = clean.model.map(|text| secrets::scrub_text(&text, redaction));
        clean.prompt = clean.prompt.map(|text| secrets::scrub_text(&text, redaction));
        clean.negative = clean.negative.map(|text| secrets::scrub_text(&text, redaction));
        secrets::strip_object(Arc::make_mut(&mut clean.options), redaction);
        clean
    }
}

/// An image placed in a collection under a name, with what is known of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Its id.
    pub id: EntryId,
    /// Its project.
    pub project: Slug,
    /// Its collection.
    pub collection: Slug,
    /// Its name inside the collection.
    pub name: EntryName,
    /// How its bytes arrived.
    pub origin: Origin,
    /// Where its bytes came from, when known.
    pub source_path: Option<String>,
    /// When it was added.
    pub created_at: Timestamp,
    /// The image itself.
    pub image: ImageInfo,
    /// How it was made, when known.
    pub generation: Option<Generation>,
    /// What people and agents think of it.
    pub annotation: Annotation,
}

/// Everything needed to add an image, apart from its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEntry {
    /// The project, created when missing.
    pub project: Slug,
    /// The collection, created when missing.
    pub collection: Slug,
    /// The name inside the collection.
    pub name: EntryName,
    /// How the bytes arrived.
    pub origin: Origin,
    /// Where the bytes came from.
    pub source_path: Option<String>,
    /// How the image was made.
    pub generation: Option<Generation>,
    /// A first judgement.
    pub annotation: AnnotationChange,
}

impl NewEntry {
    pub(crate) fn scrubbed(&self) -> (Self, Redaction) {
        let mut redaction = Redaction::default();
        let generation = self
            .generation
            .as_ref()
            .map(|generation| generation.scrubbed(&mut redaction));
        (
            Self {
                generation,
                ..self.clone()
            },
            redaction,
        )
    }

    /// Names an entry after a file's stem when no name is given.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidInput::NoName`] when the file has no stem that is a valid entry name.
    pub fn name_from_file(file_name: &str) -> Result<EntryName, InvalidInput> {
        let stem = file_name
            .rsplit(['/', '\\'])
            .next()
            .and_then(|base| base.rsplit_once('.').map_or(Some(base), |(stem, _)| Some(stem)))
            .unwrap_or_default();
        stem.parse()
            .map_err(|_invalid: InvalidName| InvalidInput::NoName {
                file: file_name.to_owned(),
            })
    }
}

impl NewEntry {
    pub(crate) fn check_text_limits(&self) -> Result<(), InvalidInput> {
        if let Some(path) = &self.source_path {
            check_text("source path", path, MAX_SOURCE_PATH_BYTES)?;
        }
        if let Some(generation) = &self.generation {
            if let Some(prompt) = &generation.prompt {
                check_text("prompt", prompt, MAX_PROMPT_BYTES)?;
            }
            if let Some(negative) = &generation.negative {
                check_text("negative prompt", negative, MAX_PROMPT_BYTES)?;
            }
            check_options(&generation.options)?;
        }
        Ok(())
    }
}

/// A stored entry's source: its path if every part is a name, else its file name, or `None`.
#[must_use]
pub fn source_label(path: &Path) -> Option<String> {
    let plain = path.components().all(|part| matches!(part, Component::Normal(_)));
    let label = if plain {
        path.iter()
            .map(OsStr::to_string_lossy)
            .collect::<Vec<_>>()
            .join("/")
    } else {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    (!label.is_empty()).then_some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_named_after_its_file_stem() {
        assert_eq!(
            NewEntry::name_from_file("out/casino_a.png").unwrap().as_str(),
            "casino_a"
        );
        assert_eq!(NewEntry::name_from_file("plain").unwrap().as_str(), "plain");
        NewEntry::name_from_file(".png").unwrap_err();
    }

    #[test]
    fn a_windows_path_is_named_after_its_file_stem() {
        assert_eq!(
            NewEntry::name_from_file(r"..\..\evil.png").unwrap().as_str(),
            "evil"
        );
        assert_eq!(
            NewEntry::name_from_file(r"C:\out\casino_a.png").unwrap().as_str(),
            "casino_a"
        );
    }

    #[test]
    fn entry_ids_are_positive_numbers() {
        assert_eq!("42".parse::<EntryId>().unwrap().get(), 42);
        "0".parse::<EntryId>().unwrap_err();
        "abc".parse::<EntryId>().unwrap_err();
    }

    #[test]
    fn a_label_with_nothing_left_to_name_is_not_stored() {
        for path in ["", ".", "..", "/", "x/.."] {
            assert_eq!(source_label(Path::new(path)), None, "{path:?}");
        }
    }

    #[test]
    fn a_trailing_slash_is_dropped_from_a_label() {
        assert_eq!(source_label(Path::new("photo/")), Some("photo".to_owned()));
        assert_eq!(
            source_label(Path::new("sub/photo/")),
            Some("sub/photo".to_owned())
        );
    }

    #[test]
    fn a_non_utf8_name_is_reduced_lossily() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(OsStr::from_bytes(b"ph\xffoto.png"));
        assert_eq!(source_label(path), Some("ph\u{fffd}oto.png".to_owned()));
    }
}
