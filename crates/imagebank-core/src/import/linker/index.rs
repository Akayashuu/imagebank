use std::cmp::{Ordering, Reverse};
use std::iter;

use serde_json::{Map, Value};
use thiserror::Error;

use crate::image::ImageFormat;

pub(super) const MAX_REFERENCE_SEPARATORS: usize = 32;

#[derive(Debug, Default)]
pub(super) struct Index {
    references: Vec<Box<str>>,
    whole: Table,
    folders: Table,
    names: Table,
    too_deep: Vec<TooDeep>,
}

#[derive(Debug, Default)]
struct Table {
    entries: Vec<Entry>,
    tree: Vec<Option<Best>>,
    trimmed: bool,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    reference: u32,
    best: Best,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "the manifest holds {value}, past the {} that the index can address, so it cannot be indexed",
    u32::MAX
)]
pub(in crate::import) struct IndexOverflow {
    value: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooDeep {
    pub(super) position: usize,
    pub(super) separators: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Best {
    length: u32,
    job: Reverse<u32>,
}

impl Index {
    pub(super) fn build<'a>(
        jobs: impl Iterator<Item = (usize, &'a Map<String, Value>)>,
    ) -> Result<Self, IndexOverflow> {
        let mut index = Self {
            folders: Table::trimmed(),
            ..Self::default()
        };
        for (position, job) in jobs {
            let job_position = narrow(position)?;
            if let Some(name) = job.get("name").and_then(Value::as_str) {
                let reference = index.intern(name)?;
                index.names.push(
                    reference,
                    Best {
                        length: narrow(name.len())?,
                        job: Reverse(job_position),
                    },
                );
            }
            for reference in references(job) {
                let separators = reference.matches('/').count();
                if separators > MAX_REFERENCE_SEPARATORS {
                    index.too_deep.push(TooDeep { position, separators });
                    continue;
                }
                let id = index.intern(reference)?;
                let candidate = Best {
                    length: narrow(reference.len())?,
                    job: Reverse(job_position),
                };
                index.whole.push(id, candidate);
                let folder = reference.trim_end_matches('/');
                if !ImageFormat::has_image_extension(reference) && !folder.is_empty() {
                    index.folders.push(id, candidate);
                }
            }
        }
        index.whole.settle(&index.references);
        index.folders.settle(&index.references);
        index.names.settle(&index.references);
        Ok(index)
    }

    fn intern(&mut self, text: &str) -> Result<u32, IndexOverflow> {
        self.references.push(Box::from(text));
        narrow(self.references.len().saturating_sub(1))
    }

    pub(super) fn best_reference(&self, relative_path: &str) -> Option<usize> {
        let by_path = self.whole.boundary(&self.references, relative_path);
        let by_file_name = suffixes(relative_path)
            .filter_map(|suffix| self.whole.exact(&self.references, suffix))
            .max();
        let by_folder = ancestors(relative_path)
            .filter_map(|ancestor| self.folders.boundary(&self.references, ancestor))
            .max();
        by_path
            .or(by_file_name)
            .or(by_folder)
            .map(|best| wide(best.job.0))
    }

    pub(super) fn named(&self, stem: &str) -> Option<usize> {
        self.names
            .exact(&self.references, stem)
            .map(|best| wide(best.job.0))
    }

    pub(super) fn too_deep(&self) -> &[TooDeep] {
        &self.too_deep
    }

    #[cfg(test)]
    pub(super) fn owned_text_bytes(&self) -> usize {
        self.references.iter().map(|text| text.len()).sum()
    }
}

impl Table {
    fn trimmed() -> Self {
        Self {
            trimmed: true,
            ..Self::default()
        }
    }

    fn push(&mut self, reference: u32, best: Best) {
        self.entries.push(Entry { reference, best });
    }

    fn settle(&mut self, references: &[Box<str>]) {
        let trimmed = self.trimmed;
        self.entries.sort_unstable_by(|left, right| {
            key_of(references, trimmed, left)
                .bytes()
                .rev()
                .cmp(key_of(references, trimmed, right).bytes().rev())
        });
        self.entries.dedup_by(|later, kept| {
            let same_key = key_of(references, trimmed, later) == key_of(references, trimmed, kept);
            if same_key {
                kept.best = kept.best.max(later.best);
            }
            same_key
        });
        self.build_tree();
    }

    fn build_tree(&mut self) {
        let size = self.entries.len();
        self.tree = vec![None; size.saturating_mul(2)];
        for (offset, entry) in self.entries.iter().enumerate() {
            if let Some(leaf) = self.tree.get_mut(size.saturating_add(offset)) {
                *leaf = Some(entry.best);
            }
        }
        for node in (1..size).rev() {
            let merged = self
                .tree_at(node.saturating_mul(2))
                .max(self.tree_at(node.saturating_mul(2).saturating_add(1)));
            if let Some(slot) = self.tree.get_mut(node) {
                *slot = merged;
            }
        }
    }

    fn tree_at(&self, node: usize) -> Option<Best> {
        self.tree.get(node).copied().flatten()
    }

    fn exact(&self, references: &[Box<str>], key: &str) -> Option<Best> {
        let trimmed = self.trimmed;
        let position = self
            .entries
            .binary_search_by(|entry| {
                key_of(references, trimmed, entry)
                    .bytes()
                    .rev()
                    .cmp(key.bytes().rev())
            })
            .ok()?;
        self.entries.get(position).map(|entry| entry.best)
    }

    fn boundary(&self, references: &[Box<str>], key: &str) -> Option<Best> {
        let trimmed = self.trimmed;
        let exact = self.exact(references, key);
        let mut prefix: Vec<u8> = key.bytes().rev().collect();
        prefix.push(b'/');
        let reversed = |entry: &Entry| key_of(references, trimmed, entry).bytes().rev();
        let low = self
            .entries
            .partition_point(|entry| reversed(entry).cmp(prefix.iter().copied()) == Ordering::Less);
        let high = self.entries.partition_point(|entry| {
            reversed(entry).cmp(prefix.iter().copied()) == Ordering::Less
                || reversed(entry).take(prefix.len()).eq(prefix.iter().copied())
        });
        exact.max(self.range_best(low, high))
    }

    fn range_best(&self, low: usize, high: usize) -> Option<Best> {
        let size = self.entries.len();
        let mut left = low.saturating_add(size);
        let mut right = high.saturating_add(size);
        let mut best = None;
        while left < right {
            if left & 1 == 1 {
                best = best.max(self.tree_at(left));
                left = left.saturating_add(1);
            }
            if right & 1 == 1 {
                right = right.saturating_sub(1);
                best = best.max(self.tree_at(right));
            }
            left >>= 1;
            right >>= 1;
        }
        best
    }
}

fn key_of<'a>(references: &'a [Box<str>], trimmed: bool, entry: &Entry) -> &'a str {
    let text = references.get(wide(entry.reference)).map_or("", |text| &**text);
    if trimmed { text.trim_end_matches('/') } else { text }
}

fn narrow(value: usize) -> Result<u32, IndexOverflow> {
    u32::try_from(value).map_err(|_source| IndexOverflow { value })
}

fn wide(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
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
    once_start(text).filter_map(move |start| text.get(start..))
}

fn once_start(text: &str) -> impl Iterator<Item = usize> + '_ {
    iter::once(0).chain(text.match_indices('/').map(|(index, _)| index.saturating_add(1)))
}

fn ancestors(relative_path: &str) -> impl Iterator<Item = &str> {
    let mut next = relative_path.rsplit_once('/').map(|(directory, _)| directory);
    iter::from_fn(move || {
        let current = next?;
        next = current.rsplit_once('/').map(|(parent, _)| parent);
        Some(current)
    })
}

#[cfg(test)]
mod size_tests {
    use super::{Best, Entry, IndexOverflow, narrow};

    #[test]
    fn an_index_entry_is_twelve_bytes() {
        assert_eq!(size_of::<Entry>(), 12);
        assert_eq!(size_of::<Best>(), 8);
    }

    #[test]
    fn a_value_past_the_index_width_is_not_narrowed() {
        assert_eq!(
            narrow(usize::MAX).unwrap_err(),
            IndexOverflow { value: usize::MAX }
        );
        assert_eq!(narrow(7).ok(), Some(7));
    }
}
