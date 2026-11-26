use std::cmp::Reverse;
use std::collections::HashMap;
use std::iter::{self, once};

use serde_json::{Map, Value};

use crate::image::ImageFormat;

#[derive(Debug, Default)]
pub(super) struct Index {
    paths: HashMap<String, Best>,
    file_names: HashMap<String, Best>,
    folders: HashMap<String, Best>,
    names: HashMap<String, usize>,
    too_deep: Vec<TooDeep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooDeep {
    pub(super) position: usize,
    pub(super) separators: usize,
}

pub(super) const MAX_REFERENCE_SEPARATORS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Best {
    length: usize,
    job: Reverse<usize>,
}

impl Index {
    pub(super) fn build<'a>(jobs: impl Iterator<Item = (usize, &'a Map<String, Value>)>) -> Self {
        let mut index = Self::default();
        for (position, job) in jobs {
            if let Some(name) = job.get("name").and_then(Value::as_str) {
                index.names.entry(name.to_owned()).or_insert(position);
            }
            for reference in references(job) {
                let separators = reference.matches('/').count();
                if separators > MAX_REFERENCE_SEPARATORS {
                    index.too_deep.push(TooDeep { position, separators });
                    continue;
                }
                let candidate = Best {
                    length: reference.len(),
                    job: Reverse(position),
                };
                for suffix in suffixes(reference) {
                    offer(&mut index.paths, suffix, candidate);
                }
                offer(&mut index.file_names, reference, candidate);
                let folder = reference.trim_end_matches('/');
                if !ImageFormat::has_image_extension(reference) && !folder.is_empty() {
                    for suffix in suffixes(folder) {
                        offer(&mut index.folders, suffix, candidate);
                    }
                }
            }
        }
        index
    }

    pub(super) fn best_reference(&self, relative_path: &str) -> Option<usize> {
        let by_path = self.paths.get(relative_path).copied();
        let by_file_name = suffixes(relative_path)
            .filter_map(|suffix| self.file_names.get(suffix).copied())
            .max();
        let by_folder = ancestors(relative_path)
            .filter_map(|ancestor| self.folders.get(ancestor).copied())
            .max();
        by_path.or(by_file_name).or(by_folder).map(|best| best.job.0)
    }

    pub(super) fn named(&self, stem: &str) -> Option<usize> {
        self.names.get(stem).copied()
    }

    pub(super) fn too_deep(&self) -> &[TooDeep] {
        &self.too_deep
    }

    #[cfg(test)]
    pub(super) fn key_count(&self) -> usize {
        self.paths
            .len()
            .saturating_add(self.file_names.len())
            .saturating_add(self.folders.len())
    }
}

fn offer(map: &mut HashMap<String, Best>, key: &str, candidate: Best) {
    let held = map.entry(key.to_owned()).or_insert(candidate);
    *held = (*held).max(candidate);
}

fn references(job: &Map<String, Value>) -> impl Iterator<Item = &str> {
    job.values()
        .flat_map(direct_strings)
        .map(|reference| reference.trim().trim_start_matches("./"))
}

fn direct_strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Vec::new(),
    }
}

fn suffixes(text: &str) -> impl Iterator<Item = &str> {
    once(text).chain(
        text.match_indices('/')
            .filter_map(move |(index, _)| text.get(index.saturating_add(1)..)),
    )
}

fn ancestors(relative_path: &str) -> impl Iterator<Item = &str> {
    let mut next = relative_path.rsplit_once('/').map(|(directory, _)| directory);
    iter::from_fn(move || {
        let current = next?;
        next = current.rsplit_once('/').map(|(parent, _)| parent);
        Some(current)
    })
}
