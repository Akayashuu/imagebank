use std::cell::OnceCell;
use std::io;
use std::path::Path;
use std::string::FromUtf8Error;

mod index;
mod locations;
mod parse;

pub(super) use self::index::IndexOverflow;
use self::index::{Index, MAX_REFERENCE_SEPARATORS};
use self::locations::{LocationBudget, Locations, MAX_JOB_DEPTH};
use serde_json::{Map, Value};
use thiserror::Error;

use super::secrets::{self, Findings};
use crate::entry::Generation;
use crate::error::BankError;
use crate::file::read_regular_file;
use crate::name::Slug;

const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub(super) enum ManifestError {
    #[error(transparent)]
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

#[derive(Debug)]
struct ScrubbedJob {
    model: Option<String>,
    prompt: Option<String>,
    negative: Option<String>,
    seed: Option<i64>,
    size: Option<u32>,
    options: Map<String, Value>,
    scrub: Findings,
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

    pub(super) fn purpose(&self, findings: &mut Findings) -> String {
        let purpose = self
            .root()
            .and_then(|root| first_text(root, &["purpose", "subject"]))
            .unwrap_or_default();
        secrets::scrub_text(&purpose, findings)
    }

    pub(super) fn metadata(&self, findings: &mut Findings) -> Map<String, Value> {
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
        findings: &mut Findings,
    ) -> Result<Option<Generation>, IndexOverflow> {
        let Some(position) = self.position_for(relative_path)? else {
            return Ok(None);
        };
        let Some(job) = self.scrubbed_job(position) else {
            return Ok(None);
        };
        findings.dropped = findings.dropped.saturating_add(job.scrub.dropped);
        findings.redacted = findings.redacted.saturating_add(job.scrub.redacted);
        Ok(Some(Generation {
            generator: generator.clone(),
            model: job.model.clone(),
            prompt: job.prompt.clone(),
            negative: job.negative.clone(),
            seed: job.seed,
            size: job.size,
            options: job.options.clone(),
        }))
    }

    fn scrubbed_job(&self, position: usize) -> Option<&ScrubbedJob> {
        self.scrubbed
            .get(position)?
            .get_or_init(|| self.scrub(position).map(Box::new))
            .as_deref()
    }

    fn scrub(&self, position: usize) -> Option<ScrubbedJob> {
        let job = self.job(position)?;
        let mut scrub = Findings::default();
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
            options,
            scrub,
        })
    }

    fn batch_model(&self, findings: &mut Findings) -> Option<String> {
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

fn scrubbed(text: Option<String>, findings: &mut Findings) -> Option<String> {
    text.map(|text| secrets::scrub_text(&text, findings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn manifest(text: &str) -> Manifest {
        Manifest::parse(text).unwrap()
    }

    fn pixellab() -> Slug {
        "pixellab".parse().unwrap()
    }

    #[test]
    fn an_exact_path_wins_over_a_name_match() {
        let batch = manifest(
            r#"{"api":{"model_name":"generate_image_new"},"jobs":[
                {"name":"casino_a","description":"wrong one","seed":1},
                {"name":"other","description":"purple dice pet","seed":11,"size":256,
                 "output":"sources/concepts/casino_a.png"}]}"#,
        );
        let generation = batch
            .generation(
                "sources/concepts/casino_a.png",
                &pixellab(),
                &mut Findings::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("purple dice pet"));
        assert_eq!(generation.seed, Some(11));
        assert_eq!(generation.size, Some(256));
        assert_eq!(generation.model.as_deref(), Some("generate_image_new"));
    }

    #[test]
    fn frames_link_to_the_job_owning_their_folder() {
        let batch = manifest(
            r#"{"steps":[{"jobs":[
                {"name":"walk","description":"walk cycle","output":"sources/anim"},
                {"name":"walk_north","description":"north walk","output":"sources/anim/north"}]}]}"#,
        );
        let generation = batch
            .generation(
                "sources/anim/north/frame_0.png",
                &pixellab(),
                &mut Findings::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("north walk"));
    }

    #[test]
    fn a_folder_reference_must_be_an_ancestor_of_the_image() {
        let wrong =
            manifest(r#"{"jobs":[{"name":"walk","description":"wrong folder","output":"x/sources/anim"}]}"#);
        assert!(
            wrong
                .generation("sources/anim/f.png", &pixellab(), &mut Findings::default(),)
                .unwrap()
                .is_none()
        );
        let right =
            manifest(r#"{"jobs":[{"name":"walk","description":"right folder","output":"./sources/anim/"}]}"#);
        let generation = right
            .generation("sources/anim/north/f.png", &pixellab(), &mut Findings::default())
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("right folder"));
    }

    #[test]
    fn a_secret_shaped_key_at_the_cut_is_not_printed_in_the_reason() {
        let secret = "sk_live_SECRETKEY1234567890";
        let mut text = String::from("{}");
        for level in (1..=17).rev() {
            let key = if level == 17 { secret } else { "k" };
            text = format!("{{\"{key}\":{text}}}");
        }
        let reasons = manifest(&text).unlinkable();
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("is nested deeper than 16 levels"));
        assert!(!reasons[0].contains("SECRET"), "{}", reasons[0]);
        assert!(reasons[0].contains(&"/?".repeat(17)), "{}", reasons[0]);
    }

    #[test]
    fn an_animation_job_gives_its_action_as_prompt() {
        let batch = manifest(
            r#"{"jobs":[{"name":"eating","action":"munches a fish","source":"sources/animations/eating/"}]}"#,
        );
        let generation = batch
            .generation(
                "sources/animations/eating/f000.png",
                &pixellab(),
                &mut Findings::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("munches a fish"));
    }

    #[test]
    fn a_job_named_after_the_stem_is_the_last_resort() {
        let batch = manifest(r#"{"jobs":[{"name":"hero","prompt":"a knight"}]}"#);
        let generation = batch
            .generation("out/hero.png", &pixellab(), &mut Findings::default())
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("a knight"));
        assert!(
            batch
                .generation("out/villain.png", &pixellab(), &mut Findings::default())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn secrets_never_reach_options_or_metadata() {
        let batch = manifest(
            r#"{"purpose":"pets","api_key":"k","api":{"token":"t"},
                "jobs":[{"name":"hero","prompt":"x","auth":{"password":"p"}}]}"#,
        );
        let mut findings = Findings::default();
        let generation = batch
            .generation("hero.png", &pixellab(), &mut findings)
            .unwrap()
            .unwrap();
        let metadata = batch.metadata(&mut findings);
        assert!(!Value::Object(generation.options).to_string().contains("password"));
        assert!(!Value::Object(metadata).to_string().contains("api_key"));
        assert_eq!(batch.purpose(&mut findings), "pets");
        assert!(findings.dropped > 0);
    }

    fn notes_job(count: usize) -> String {
        let notes: Vec<String> = (0..count).map(|index| format!("note {index}")).collect();
        serde_json::json!({
            "jobs": [{
                "name": "walk",
                "description": "walk cycle",
                "output": "sources/anim",
                "notes": notes,
            }]
        })
        .to_string()
    }

    #[test]
    fn a_job_with_a_large_notes_array_stays_fast_across_its_images() {
        let batch = manifest(&notes_job(100_000));
        let started = Instant::now();
        let mut findings = Findings::default();
        for index in 0..500 {
            let generation = batch
                .generation(
                    &format!("sources/anim/frame_{index}.png"),
                    &pixellab(),
                    &mut findings,
                )
                .unwrap()
                .unwrap();
            assert_eq!(generation.prompt.as_deref(), Some("walk cycle"));
            assert!(!generation.options.contains_key("notes"));
        }
        assert!(
            started.elapsed() < Duration::from_millis(120),
            "500 images of one job took {:?}",
            started.elapsed()
        );
        assert_eq!(findings.dropped, 500);
    }

    #[test]
    fn a_manifest_with_more_values_than_the_budget_is_refused_while_it_is_read() {
        let values = vec!["0"; locations::MAX_MANIFEST_VALUES].join(",");
        let text = format!("{{\"jobs\":[{values}]}}");
        assert!(matches!(
            Manifest::parse(&text),
            Err(ManifestError::Budget(LocationBudget::Values))
        ));
    }

    #[test]
    fn a_manifest_with_more_job_locations_than_the_budget_is_refused() {
        let jobs = vec!["{}"; locations::MAX_LOCATION_NODES].join(",");
        let text = format!("{{\"jobs\":[{jobs}]}}");
        assert!(matches!(
            Manifest::parse(&text),
            Err(ManifestError::Budget(LocationBudget::Nodes))
        ));
    }

    #[test]
    fn a_manifest_text_past_the_byte_cap_is_refused_by_parse() {
        let text = format!(
            "{{}}{}",
            " ".repeat(usize::try_from(MAX_MANIFEST_BYTES).unwrap_or(usize::MAX) + 1)
        );
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::TooLarge)));
    }
}

#[cfg(test)]
mod index_tests;
