use std::io;
use std::path::Path;
use std::string::FromUtf8Error;

mod index;
mod locations;

pub(super) use self::index::IndexOverflow;
use self::index::{Index, MAX_REFERENCE_SEPARATORS};
use self::locations::{Locations, MAX_JOB_DEPTH};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::entry::Generation;
use crate::error::BankError;
use crate::file::read_regular_file;
use crate::name::Slug;

const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

const SECRET_KEYS: [&str; 19] = [
    "secret",
    "token",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "private_key",
    "access_key",
    "secret_key",
    "client_secret",
    "access_token",
    "refresh_token",
    "auth_token",
    "bearer_token",
    "id_token",
    "session_token",
    "api_token",
];

const TOKEN_SUFFIX: &str = "_token";

const SECRET_SUFFIXES: [&str; 5] = ["_secret", "_password", "_api_key", "_private_key", "_access_key"];

/// Why a manifest could not be read as a JSON object.
#[derive(Debug, Error)]
pub(super) enum ManifestError {
    /// The file exists but cannot be read as a bounded regular file.
    #[error(transparent)]
    File(#[from] BankError),
    /// The bytes are not UTF-8 text.
    #[error("the manifest is not UTF-8 text")]
    Encoding(#[source] FromUtf8Error),
    /// The text is not JSON.
    #[error("the manifest is not valid JSON")]
    Json(#[source] serde_json::Error),
    /// The JSON is not an object.
    #[error("the manifest is not a JSON object")]
    NotAnObject,
    /// The jobs cannot be indexed within the index's address width.
    #[error(transparent)]
    Index(#[from] IndexOverflow),
}

/// A batch manifest, read once, then asked for the job behind each image.
#[derive(Debug)]
pub(super) struct Manifest {
    document: Value,
    locations: Locations,
    index: Index,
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
        let document: Value = serde_json::from_str(text).map_err(ManifestError::Json)?;
        if !document.is_object() {
            return Err(ManifestError::NotAnObject);
        }
        let locations = Locations::collect(&document);
        let index = Index::build(locations.jobs.iter().enumerate().filter_map(|(position, &node)| {
            let job = locations.value_at(&document, node)?.as_object()?;
            Some((position, job))
        }))?;
        Ok(Self {
            document,
            locations,
            index,
        })
    }

    #[cfg(test)]
    pub(super) fn location_bytes(&self) -> usize {
        self.locations.key_bytes()
    }

    fn root(&self) -> Option<&Map<String, Value>> {
        self.document.as_object()
    }

    pub(super) fn purpose(&self) -> String {
        self.root()
            .and_then(|root| first_text(root, &["purpose", "subject"]))
            .unwrap_or_default()
    }

    pub(super) fn metadata(&self, dropped: &mut Vec<String>) -> Map<String, Value> {
        let mut metadata: Map<String, Value> = self
            .root()
            .into_iter()
            .flat_map(Map::iter)
            .filter(|(_, value)| !holds_objects(value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        strip_secrets(&mut metadata, dropped);
        metadata
    }

    pub(super) fn generation(
        &self,
        relative_path: &str,
        generator: &Slug,
        dropped: &mut Vec<String>,
    ) -> Result<Option<Generation>, IndexOverflow> {
        let Some(job) = self.job_for(relative_path)? else {
            return Ok(None);
        };
        let mut options = job.clone();
        strip_secrets(&mut options, dropped);
        Ok(Some(Generation {
            generator: generator.clone(),
            model: first_text(job, &["model", "model_name"]).or_else(|| self.batch_model()),
            prompt: first_text(job, &["description", "prompt", "action"]),
            negative: first_text(job, &["negative", "negative_description"]),
            seed: job.get("seed").and_then(Value::as_i64),
            size: ["size", "image_size", "output_size"]
                .iter()
                .find_map(|key| job.get(*key).and_then(pixel_size)),
            options,
        }))
    }

    fn batch_model(&self) -> Option<String> {
        let root = self.root()?;
        root.get("api")
            .and_then(Value::as_object)
            .and_then(|api| first_text(api, &["model_name", "model"]))
            .or_else(|| first_text(root, &["model"]))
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

    fn job_for(&self, relative_path: &str) -> Result<Option<&Map<String, Value>>, IndexOverflow> {
        let position = match self.index.best_reference(relative_path)? {
            Some(position) => Some(position),
            None => self.index.named(file_stem(relative_path))?,
        };
        Ok(position.and_then(|position| self.job(position)))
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

fn is_secret(key: &str, value: &Value) -> bool {
    let normalized = key.to_ascii_lowercase().replace('-', "_");
    SECRET_KEYS.contains(&normalized.as_str())
        || SECRET_SUFFIXES.iter().any(|suffix| normalized.ends_with(suffix))
        || (normalized.ends_with(TOKEN_SUFFIX) && value.is_string())
}

fn strip_secrets(object: &mut Map<String, Value>, dropped: &mut Vec<String>) {
    let secret_keys: Vec<String> = object
        .iter()
        .filter(|(key, value)| is_secret(key, value))
        .map(|(key, _)| key.clone())
        .collect();
    for key in secret_keys {
        object.remove(&key);
        record_dropped(dropped, key);
    }
    for value in object.values_mut() {
        strip_nested(value, dropped);
    }
}

fn record_dropped(dropped: &mut Vec<String>, key: String) {
    if !dropped.contains(&key) {
        dropped.push(key);
    }
}

fn strip_nested(value: &mut Value, dropped: &mut Vec<String>) {
    match value {
        Value::Object(object) => strip_secrets(object, dropped),
        Value::Array(items) => {
            for item in items {
                strip_nested(item, dropped);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            .generation("sources/concepts/casino_a.png", &pixellab(), &mut Vec::new())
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
            .generation("sources/anim/north/frame_0.png", &pixellab(), &mut Vec::new())
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("north walk"));
    }

    #[test]
    fn an_animation_job_gives_its_action_as_prompt() {
        let batch = manifest(
            r#"{"jobs":[{"name":"eating","action":"munches a fish","source":"sources/animations/eating/"}]}"#,
        );
        let generation = batch
            .generation("sources/animations/eating/f000.png", &pixellab(), &mut Vec::new())
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("munches a fish"));
    }

    #[test]
    fn a_job_named_after_the_stem_is_the_last_resort() {
        let batch = manifest(r#"{"jobs":[{"name":"hero","prompt":"a knight"}]}"#);
        let generation = batch
            .generation("out/hero.png", &pixellab(), &mut Vec::new())
            .unwrap()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("a knight"));
        assert!(
            batch
                .generation("out/villain.png", &pixellab(), &mut Vec::new())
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
        let mut dropped = Vec::new();
        let generation = batch
            .generation("hero.png", &pixellab(), &mut dropped)
            .unwrap()
            .unwrap();
        let metadata = batch.metadata(&mut dropped);
        assert!(!Value::Object(generation.options).to_string().contains("password"));
        assert!(!Value::Object(metadata.clone()).to_string().contains("api_key"));
        assert!(!metadata.contains_key("jobs"));
        assert!(metadata.contains_key("api"));
        assert_eq!(batch.purpose(), "pets");
        assert_eq!(dropped, ["password", "api_key", "token"]);
    }

    #[test]
    fn a_key_dropped_by_many_jobs_is_listed_once() {
        let batch = manifest(r#"{"jobs":[{"name":"a","api_key":"k"},{"name":"b","api_key":"k"}]}"#);
        let mut dropped = Vec::new();
        for stem in ["a", "b"] {
            batch
                .generation(&format!("{stem}.png"), &pixellab(), &mut dropped)
                .unwrap();
        }
        assert_eq!(dropped, ["api_key"]);
    }

    #[test]
    fn exact_secret_names_are_dropped_in_any_case_and_spelling() {
        for key in [
            "secret",
            "token",
            "password",
            "passwd",
            "api_key",
            "apikey",
            "authorization",
            "cookie",
            "private_key",
            "access_key",
            "secret_key",
            "client_secret",
            "API-Key",
            "Secret_Key",
            "Cookie",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn secret_suffixes_are_dropped() {
        for key in [
            "db_secret",
            "root_password",
            "openai_api_key",
            "ssh_private_key",
            "aws_access_key",
            "x-api-key",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn provider_tokens_with_a_string_value_are_dropped() {
        let batch = manifest(
            r#"{"purpose":"pets","github_token":"ghp_x","hf_token":"hf_x","slack_token":"xoxb-x",
                "discord_token":"d","gitlab_token":"g"}"#,
        );
        let mut dropped = Vec::new();
        let metadata = batch.metadata(&mut dropped);
        assert!(!metadata.keys().any(|key| key.ends_with("_token")));
        for key in [
            "github_token",
            "hf_token",
            "slack_token",
            "discord_token",
            "gitlab_token",
        ] {
            assert!(
                dropped.iter().any(|dropped| dropped == key),
                "{key} should be dropped"
            );
        }
    }

    #[test]
    fn token_counts_and_flags_are_kept_whatever_the_key() {
        let batch = manifest(
            r#"{"purpose":"pets","prompt_token":5,"max_tokens":256,"tokens_used":3,
                "keyframe":true,"cache_token":false,"stop_token":null,"sampling_token":[1]}"#,
        );
        let mut dropped = Vec::new();
        let metadata = batch.metadata(&mut dropped);
        for key in [
            "prompt_token",
            "max_tokens",
            "tokens_used",
            "keyframe",
            "cache_token",
            "stop_token",
            "sampling_token",
        ] {
            assert!(metadata.contains_key(key), "{key} should be kept");
        }
        assert_eq!(dropped, Vec::<String>::new());
    }

    #[test]
    fn token_names_are_dropped_exactly() {
        for key in [
            "access_token",
            "refresh_token",
            "auth_token",
            "bearer_token",
            "id_token",
            "session_token",
            "api_token",
        ] {
            assert!(is_secret(key, &Value::Null), "{key} should be dropped");
        }
    }

    #[test]
    fn token_words_in_prompts_and_counts_are_kept() {
        for key in ["prompt_token", "max_tokens", "tokens_used", "keyframe"] {
            assert!(!is_secret(key, &Value::Null), "{key} should be kept");
        }
    }

    #[test]
    fn ordinary_keys_are_kept() {
        for key in [
            "prompt",
            "seed",
            "keyboard",
            "monkey",
            "tokens_count",
            "description",
        ] {
            assert!(!is_secret(key, &Value::Null), "{key} should be kept");
        }
    }
}

#[cfg(test)]
mod index_tests;
