#[cfg(test)]
use std::cell::Cell;
use std::cell::OnceCell;
use std::io;
use std::path::Path;
use std::string::FromUtf8Error;
use std::sync::Arc;

mod index;
mod locations;
mod options;
mod parse;

pub(super) use self::index::IndexOverflow;
use self::index::{Index, MAX_REFERENCE_SEPARATORS};
use self::locations::{LocationBudget, Locations, MAX_JOB_DEPTH};
use self::options::{JobOptions, MAX_JOB_OPTIONS_BYTES};
use serde_json::{Map, Value};
use thiserror::Error;

use super::secrets::{self, Redaction};
use crate::entry::Generation;
use crate::error::BankError;
use crate::file::read_regular_file;
use crate::name::Slug;

const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    static JOB_SCRUBS: Cell<usize> = const { Cell::new(0) };
}

#[derive(Debug, Error)]
pub(super) enum ManifestError {
    #[error("{}", .0.import_reason())]
    File(#[from] BankError),
    #[error("the manifest is not UTF-8 text")]
    Encoding(#[source] FromUtf8Error),
    #[error("the manifest is not valid JSON")]
    Json(#[source] serde_json::Error),
    #[error("the manifest is not a JSON object")]
    NotAnObject,
    #[error(transparent)]
    Index(#[from] IndexOverflow),
    #[error(transparent)]
    Budget(#[from] LocationBudget),
    #[error("the manifest is larger than {MAX_MANIFEST_BYTES} bytes, the most the importer reads")]
    TooLarge,
}

#[derive(Debug)]
pub(super) struct Manifest {
    document: Value,
    locations: Locations,
    index: Index,
    scrubbed: Vec<OnceCell<Option<Box<ScrubbedJob>>>>,
}

pub(super) enum Linking {
    Unlinked,
    Linked(ScrubbedGeneration),
    Refused(String),
}

#[derive(Debug)]
pub(crate) struct ScrubbedGeneration(Generation);

impl ScrubbedGeneration {
    pub(crate) fn into_generation(self) -> Generation {
        self.0
    }
}

#[derive(Debug)]
struct ScrubbedJob {
    model: Option<String>,
    prompt: Option<String>,
    negative: Option<String>,
    seed: Option<i64>,
    size: Option<u32>,
    options: JobOptions,
    scrub: Redaction,
}

impl ManifestError {
    pub(super) fn rebased(self, base: &Path, root: &Path) -> Self {
        match self {
            Self::File(error) => Self::File(error.rebased(base, root)),
            other @ (Self::Encoding(_)
            | Self::Json(_)
            | Self::NotAnObject
            | Self::Index(_)
            | Self::Budget(_)
            | Self::TooLarge) => other,
        }
    }
}

impl Manifest {
    pub(super) fn load(path: &Path) -> Result<Option<Self>, ManifestError> {
        let bytes = match read_regular_file(path, MAX_MANIFEST_BYTES) {
            Ok(bytes) => bytes,
            Err(BankError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(ManifestError::File(error)),
        };
        let text = String::from_utf8(bytes).map_err(ManifestError::Encoding)?;
        Self::parse(&text).map(Some)
    }

    pub(super) fn parse(text: &str) -> Result<Self, ManifestError> {
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_MANIFEST_BYTES {
            return Err(ManifestError::TooLarge);
        }
        let document = parse::read(text)?;
        if !document.is_object() {
            return Err(ManifestError::NotAnObject);
        }
        let locations = Locations::collect(&document)?;
        let index = Index::build(locations.jobs.iter().enumerate().filter_map(|(position, &node)| {
            let job = locations.value_at(&document, node)?.as_object()?;
            Some((position, job))
        }))?;
        let scrubbed = (0..locations.jobs.len()).map(|_| OnceCell::new()).collect();
        Ok(Self {
            document,
            locations,
            index,
            scrubbed,
        })
    }

    fn root(&self) -> Option<&Map<String, Value>> {
        self.document.as_object()
    }

    pub(super) fn purpose(&self, findings: &mut Redaction) -> String {
        let purpose = self
            .root()
            .and_then(|root| first_text(root, &["purpose", "subject"]))
            .unwrap_or_default();
        secrets::scrub_text(&purpose, findings)
    }

    pub(super) fn metadata(&self, findings: &mut Redaction) -> Map<String, Value> {
        let mut metadata: Map<String, Value> = self
            .root()
            .into_iter()
            .flat_map(Map::iter)
            .filter(|(_, value)| !holds_objects(value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        secrets::strip_object(&mut metadata, findings);
        metadata
    }

    pub(super) fn generation(
        &self,
        relative_path: &str,
        generator: &Slug,
        findings: &mut Redaction,
    ) -> Result<Linking, IndexOverflow> {
        let Some(position) = self.position_for(relative_path)? else {
            return Ok(Linking::Unlinked);
        };
        let Some(job) = self.scrubbed_job(position) else {
            return Ok(Linking::Unlinked);
        };
        let options = match &job.options {
            JobOptions::Kept(options) => options,
            JobOptions::TooLarge { bytes } => {
                return Ok(Linking::Refused(self.refusal_reason(position, *bytes)));
            }
        };
        findings.dropped = findings.dropped.saturating_add(job.scrub.dropped);
        findings.redacted = findings.redacted.saturating_add(job.scrub.redacted);
        Ok(Linking::Linked(ScrubbedGeneration(Generation {
            generator: generator.clone(),
            model: job.model.clone(),
            prompt: job.prompt.clone(),
            negative: job.negative.clone(),
            seed: job.seed,
            size: job.size,
            options: Arc::clone(options),
        })))
    }

    pub(super) fn refused_jobs(&self) -> Vec<String> {
        (0..self.locations.jobs.len())
            .filter_map(|position| {
                let job = self.scrubbed_job(position)?;
                let JobOptions::TooLarge { bytes } = job.options else {
                    return None;
                };
                Some(self.refusal_reason(position, bytes))
            })
            .collect()
    }

    fn refusal_reason(&self, position: usize, bytes: usize) -> String {
        let pointer = self
            .locations
            .jobs
            .get(position)
            .map_or_else(String::new, |&node| self.locations.pointer(node));
        format!(
            "the job at {pointer} has options of {bytes} bytes, above the limit of {MAX_JOB_OPTIONS_BYTES} bytes, so the job is refused and none of its images is imported"
        )
    }

    fn scrubbed_job(&self, position: usize) -> Option<&ScrubbedJob> {
        self.scrubbed
            .get(position)?
            .get_or_init(|| self.scrub(position).map(Box::new))
            .as_deref()
    }

    fn scrub(&self, position: usize) -> Option<ScrubbedJob> {
        #[cfg(test)]
        JOB_SCRUBS.with(|count| count.set(count.get().saturating_add(1)));
        let job = self.job(position)?;
        let mut scrub = Redaction::default();
        let mut options = job.clone();
        secrets::strip_object(&mut options, &mut scrub);
        let model = scrubbed(first_text(job, &["model", "model_name"]), &mut scrub)
            .or_else(|| self.batch_model(&mut scrub));
        let prompt = scrubbed(first_text(job, &["description", "prompt", "action"]), &mut scrub);
        let negative = scrubbed(first_text(job, &["negative", "negative_description"]), &mut scrub);
        Some(ScrubbedJob {
            model,
            prompt,
            negative,
            seed: job.get("seed").and_then(Value::as_i64),
            size: ["size", "image_size", "output_size"]
                .iter()
                .find_map(|key| job.get(*key).and_then(pixel_size)),
            options: JobOptions::check(options),
            scrub,
        })
    }

    fn batch_model(&self, findings: &mut Redaction) -> Option<String> {
        let root = self.root()?;
        scrubbed(
            root.get("api")
                .and_then(Value::as_object)
                .and_then(|api| first_text(api, &["model_name", "model"]))
                .or_else(|| first_text(root, &["model"])),
            findings,
        )
    }

    pub(super) fn unlinkable(&self) -> Vec<String> {
        let references = self.index.too_deep().iter().map(|deep| {
            let pointer = self
                .locations
                .jobs
                .get(deep.position)
                .map_or_else(String::new, |&node| self.locations.pointer(node));
            format!(
                "the job at {pointer} has a reference with {} path separators, above the limit of {MAX_REFERENCE_SEPARATORS}, so it is not used to link images to jobs",
                deep.separators
            )
        });
        let nested = self.locations.cuts.iter().map(|&node| {
            format!(
                "the object at {} is nested deeper than {MAX_JOB_DEPTH} levels, so it is not read as a job",
                self.locations.pointer(node)
            )
        });
        references.chain(nested).collect()
    }

    fn position_for(&self, relative_path: &str) -> Result<Option<usize>, IndexOverflow> {
        match self.index.best_reference(relative_path)? {
            Some(position) => Ok(Some(position)),
            None => self.index.named(file_stem(relative_path)),
        }
    }

    fn job(&self, position: usize) -> Option<&Map<String, Value>> {
        self.locations.job(&self.document, position)
    }
}

fn file_stem(relative_path: &str) -> &str {
    let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);
    file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem)
}

fn holds_objects(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().any(Value::is_object))
}

fn first_text(object: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn pixel_size(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|size| u32::try_from(size).ok()),
        Value::Object(object) => object.get("width").and_then(pixel_size),
        Value::String(text) => text
            .split(['x', 'X'])
            .next()
            .and_then(|width| width.trim().parse().ok()),
        Value::Null | Value::Bool(_) | Value::Array(_) => None,
    }
}

fn scrubbed(text: Option<String>, findings: &mut Redaction) -> Option<String> {
    text.map(|text| secrets::scrub_text(&text, findings))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod index_tests;
