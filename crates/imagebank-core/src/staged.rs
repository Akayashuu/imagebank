use std::path::PathBuf;

use crate::entry::NewEntry;
use crate::image::ImageInfo;
use crate::import::ScrubbedGeneration;

pub(crate) struct ScrubbedEntry(NewEntry);

impl ScrubbedEntry {
    pub(crate) fn with_generation(entry: NewEntry, generation: Option<ScrubbedGeneration>) -> Self {
        Self(NewEntry {
            generation: generation.map(ScrubbedGeneration::into_generation),
            ..entry
        })
    }

    pub(crate) const fn entry(&self) -> &NewEntry {
        &self.0
    }
}

pub(crate) struct StagedImage {
    pub(crate) path: PathBuf,
    pub(crate) entry: ScrubbedEntry,
    pub(crate) image: ImageInfo,
    pub(crate) bytes: Vec<u8>,
}
