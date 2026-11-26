use std::cmp::Reverse;
use std::iter::{self, once};

use serde_json::{Map, Value};

use crate::image::ImageFormat;

pub(super) const MAX_REFERENCE_SEPARATORS: usize = 32;

#[derive(Debug, Default)]
pub(super) struct Index {
    references: Vec<Box<str>>,
    paths: Slots,
    file_names: Slots,
    folders: Slots,
    names: Slots,
    too_deep: Vec<TooDeep>,
}

type Slots = Vec<Slot>;

#[derive(Debug, Clone, Copy)]
struct Slot {
    reference: usize,
    start: usize,
    end: usize,
    best: Best,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooDeep {
    pub(super) position: usize,
    pub(super) separators: usize,
}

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
                let reference = index.intern(name);
                let candidate = Best {
                    length: name.len(),
                    job: Reverse(position),
                };
                offer(
                    &mut index.names,
                    &index.references,
                    reference,
                    0,
                    name.len(),
                    candidate,
                );
            }
            for reference in references(job) {
                let separators = reference.matches('/').count();
                if separators > MAX_REFERENCE_SEPARATORS {
                    index.too_deep.push(TooDeep { position, separators });
                    continue;
                }
                let id = index.intern(reference);
                let candidate = Best {
                    length: reference.len(),
                    job: Reverse(position),
                };
                for start in suffix_starts(reference) {
                    offer(
                        &mut index.paths,
                        &index.references,
                        id,
                        start,
                        reference.len(),
                        candidate,
                    );
                }
                offer(
                    &mut index.file_names,
                    &index.references,
                    id,
                    0,
                    reference.len(),
                    candidate,
                );
                let folder = reference.trim_end_matches('/');
                if !ImageFormat::has_image_extension(reference) && !folder.is_empty() {
                    for start in suffix_starts(folder) {
                        offer(
                            &mut index.folders,
                            &index.references,
                            id,
                            start,
                            folder.len(),
                            candidate,
                        );
                    }
                }
            }
        }
        settle(&mut index.names, &index.references);
        settle(&mut index.paths, &index.references);
        settle(&mut index.file_names, &index.references);
        settle(&mut index.folders, &index.references);
        index
    }

    fn intern(&mut self, text: &str) -> usize {
        self.references.push(Box::from(text));
        self.references.len().saturating_sub(1)
    }

    pub(super) fn best_reference(&self, relative_path: &str) -> Option<usize> {
        let by_path = best_for(&self.paths, &self.references, relative_path);
        let by_file_name = suffixes(relative_path)
            .filter_map(|suffix| best_for(&self.file_names, &self.references, suffix))
            .max();
        let by_folder = ancestors(relative_path)
            .filter_map(|ancestor| best_for(&self.folders, &self.references, ancestor))
            .max();
        by_path.or(by_file_name).or(by_folder).map(|best| best.job.0)
    }

    pub(super) fn named(&self, stem: &str) -> Option<usize> {
        best_for(&self.names, &self.references, stem).map(|best| best.job.0)
    }

    pub(super) fn too_deep(&self) -> &[TooDeep] {
        &self.too_deep
    }

    #[cfg(test)]
    pub(super) fn owned_text_bytes(&self) -> usize {
        self.references.iter().map(|text| text.len()).sum()
    }
}

fn offer(
    slots: &mut Slots,
    references: &[Box<str>],
    reference: usize,
    start: usize,
    end: usize,
    candidate: Best,
) {
    if references
        .get(reference)
        .and_then(|text| text.get(start..end))
        .is_some()
    {
        slots.push(Slot {
            reference,
            start,
            end,
            best: candidate,
        });
    }
}

fn settle(slots: &mut Slots, references: &[Box<str>]) {
    slots.sort_unstable_by(|left, right| slot_text(references, left).cmp(&slot_text(references, right)));
    slots.dedup_by(|later, kept| {
        let same_text = slot_text(references, later) == slot_text(references, kept);
        if same_text {
            kept.best = kept.best.max(later.best);
        }
        same_text
    });
}

fn best_for(slots: &Slots, references: &[Box<str>], key: &str) -> Option<Best> {
    slots
        .binary_search_by(|slot| slot_text(references, slot).cmp(&Some(key)))
        .ok()
        .and_then(|position| slots.get(position))
        .map(|slot| slot.best)
}

fn slot_text<'a>(references: &'a [Box<str>], slot: &Slot) -> Option<&'a str> {
    references.get(slot.reference)?.get(slot.start..slot.end)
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

fn suffix_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    once(0).chain(text.match_indices('/').map(|(index, _)| index.saturating_add(1)))
}

fn suffixes(text: &str) -> impl Iterator<Item = &str> {
    suffix_starts(text).filter_map(move |start| text.get(start..))
}

fn ancestors(relative_path: &str) -> impl Iterator<Item = &str> {
    let mut next = relative_path.rsplit_once('/').map(|(directory, _)| directory);
    iter::from_fn(move || {
        let current = next?;
        next = current.rsplit_once('/').map(|(parent, _)| parent);
        Some(current)
    })
}
