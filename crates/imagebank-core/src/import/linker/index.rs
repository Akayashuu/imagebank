use std::cmp::{Ordering, Reverse};
use std::iter;
use std::mem;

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
pub(in crate::import) enum IndexOverflow {
    #[error(
        "the manifest holds {value}, past the {} that the index can address, so it cannot be indexed",
        u32::MAX
    )]
    Narrow { value: usize },
    #[error("the index holds the position {value}, which this platform cannot address")]
    Widen { value: u32 },
    #[error("the index holds the slot {value}, past the slots it can address")]
    Slot { value: usize },
    #[error("the index entry points at the reference {value}, which the reference table does not hold")]
    Dangling { value: u32 },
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
        index.whole.settle(&index.references)?;
        index.folders.settle(&index.references)?;
        index.names.settle(&index.references)?;
        Ok(index)
    }

    fn intern(&mut self, text: &str) -> Result<u32, IndexOverflow> {
        let id = narrow(self.references.len())?;
        self.references.push(Box::from(text));
        Ok(id)
    }

    pub(super) fn best_reference(&self, relative_path: &str) -> Result<Option<usize>, IndexOverflow> {
        let by_path = self.whole.boundary(&self.references, relative_path)?;
        let by_file_name =
            best_of(suffixes(relative_path).map(|suffix| self.whole.exact(&self.references, suffix)))?;
        let by_folder = best_of(
            ancestors(relative_path).map(|ancestor| self.folders.boundary(&self.references, ancestor)),
        )?;
        by_path
            .or(by_file_name)
            .or(by_folder)
            .map(|best| wide(best.job.0))
            .transpose()
    }

    pub(super) fn named(&self, stem: &str) -> Result<Option<usize>, IndexOverflow> {
        self.names
            .exact(&self.references, stem)?
            .map(|best| wide(best.job.0))
            .transpose()
    }

    pub(super) fn too_deep(&self) -> &[TooDeep] {
        &self.too_deep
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

    fn settle(&mut self, references: &[Box<str>]) -> Result<(), IndexOverflow> {
        let mut keyed = Vec::with_capacity(self.entries.len());
        for entry in mem::take(&mut self.entries) {
            let key = self.key_text(references, entry.reference)?;
            keyed.push((key, entry));
        }
        keyed.sort_unstable_by(|left, right| left.0.bytes().rev().cmp(right.0.bytes().rev()));
        keyed.dedup_by(|later, kept| {
            let same_key = later.0 == kept.0;
            if same_key {
                kept.1.best = kept.1.best.max(later.1.best);
            }
            same_key
        });
        self.entries = keyed.into_iter().map(|(_, entry)| entry).collect();
        self.build_tree()
    }

    fn key_text<'a>(&self, references: &'a [Box<str>], reference: u32) -> Result<&'a str, IndexOverflow> {
        let index = wide(reference)?;
        let text: &str = references
            .get(index)
            .ok_or(IndexOverflow::Dangling { value: reference })?;
        Ok(if self.trimmed {
            text.trim_end_matches('/')
        } else {
            text
        })
    }

    fn key_at<'a>(&self, references: &'a [Box<str>], position: usize) -> Result<&'a str, IndexOverflow> {
        let entry = self
            .entries
            .get(position)
            .ok_or(IndexOverflow::Slot { value: position })?;
        self.key_text(references, entry.reference)
    }

    fn partition_point(
        &self,
        references: &[Box<str>],
        mut before: impl FnMut(&str) -> bool,
    ) -> Result<usize, IndexOverflow> {
        let mut low = 0;
        let mut high = self.entries.len();
        while low < high {
            let middle = low.midpoint(high);
            if before(self.key_at(references, middle)?) {
                low = middle
                    .checked_add(1)
                    .ok_or(IndexOverflow::Slot { value: middle })?;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    fn build_tree(&mut self) -> Result<(), IndexOverflow> {
        let size = self.entries.len();
        self.tree = vec![None; slot_count(size)?];
        for (offset, entry) in self.entries.iter().enumerate() {
            let leaf = size
                .checked_add(offset)
                .ok_or(IndexOverflow::Slot { value: size })?;
            *slot_mut(&mut self.tree, leaf)? = Some(entry.best);
        }
        for node in (1..size).rev() {
            let left = node.checked_mul(2).ok_or(IndexOverflow::Slot { value: node })?;
            let right = left.checked_add(1).ok_or(IndexOverflow::Slot { value: left })?;
            let merged = self.tree_at(left)?.max(self.tree_at(right)?);
            *slot_mut(&mut self.tree, node)? = merged;
        }
        Ok(())
    }

    fn tree_at(&self, node: usize) -> Result<Option<Best>, IndexOverflow> {
        self.tree
            .get(node)
            .copied()
            .ok_or(IndexOverflow::Slot { value: node })
    }

    fn exact(&self, references: &[Box<str>], key: &str) -> Result<Option<Best>, IndexOverflow> {
        let position = self.partition_point(references, |candidate| {
            candidate.bytes().rev().cmp(key.bytes().rev()) == Ordering::Less
        })?;
        let Some(entry) = self.entries.get(position) else {
            return Ok(None);
        };
        let found = self
            .key_at(references, position)?
            .bytes()
            .rev()
            .eq(key.bytes().rev());
        Ok(found.then_some(entry.best))
    }

    fn boundary(&self, references: &[Box<str>], key: &str) -> Result<Option<Best>, IndexOverflow> {
        let exact = self.exact(references, key)?;
        let mut prefix: Vec<u8> = key.bytes().rev().collect();
        prefix.push(b'/');
        let low = self.partition_point(references, |candidate| {
            candidate.bytes().rev().cmp(prefix.iter().copied()) == Ordering::Less
        })?;
        let high = self.partition_point(references, |candidate| {
            candidate.bytes().rev().cmp(prefix.iter().copied()) == Ordering::Less
                || candidate
                    .bytes()
                    .rev()
                    .take(prefix.len())
                    .eq(prefix.iter().copied())
        })?;
        Ok(exact.max(self.range_best(low, high)?))
    }

    fn range_best(&self, low: usize, high: usize) -> Result<Option<Best>, IndexOverflow> {
        let size = self.entries.len();
        let mut left = low.checked_add(size).ok_or(IndexOverflow::Slot { value: low })?;
        let mut right = high
            .checked_add(size)
            .ok_or(IndexOverflow::Slot { value: high })?;
        let mut best = None;
        while left < right {
            if left & 1 == 1 {
                best = best.max(self.tree_at(left)?);
                left = left.checked_add(1).ok_or(IndexOverflow::Slot { value: left })?;
            }
            if right & 1 == 1 {
                right = right.checked_sub(1).ok_or(IndexOverflow::Slot { value: right })?;
                best = best.max(self.tree_at(right)?);
            }
            left >>= 1;
            right >>= 1;
        }
        Ok(best)
    }
}

fn best_of(
    mut candidates: impl Iterator<Item = Result<Option<Best>, IndexOverflow>>,
) -> Result<Option<Best>, IndexOverflow> {
    candidates.try_fold(None, |best, candidate| candidate.map(|found| best.max(found)))
}

fn slot_count(size: usize) -> Result<usize, IndexOverflow> {
    size.checked_mul(2).ok_or(IndexOverflow::Slot { value: size })
}

fn slot_mut(tree: &mut [Option<Best>], node: usize) -> Result<&mut Option<Best>, IndexOverflow> {
    tree.get_mut(node).ok_or(IndexOverflow::Slot { value: node })
}

fn narrow(value: usize) -> Result<u32, IndexOverflow> {
    u32::try_from(value).map_err(|_source| IndexOverflow::Narrow { value })
}

fn wide(value: u32) -> Result<usize, IndexOverflow> {
    usize::try_from(value).map_err(|_source| IndexOverflow::Widen { value })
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
    iter::successors(Some(text), |rest| rest.split_once('/').map(|(_, after)| after))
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
    use std::cmp::Reverse;

    use super::super::locations::Node;
    use super::{Best, Entry, IndexOverflow, Table, narrow, slot_count};

    #[test]
    fn an_index_entry_is_twelve_bytes() {
        assert_eq!(size_of::<Entry>(), 12);
        assert_eq!(size_of::<Best>(), 8);
    }

    #[test]
    fn a_location_node_is_forty_bytes() {
        assert_eq!(size_of::<Node>(), 40);
    }

    #[test]
    fn a_value_past_the_index_width_is_not_narrowed() {
        assert_eq!(
            narrow(usize::MAX).unwrap_err(),
            IndexOverflow::Narrow { value: usize::MAX }
        );
        assert_eq!(narrow(7).ok(), Some(7));
    }

    #[test]
    fn an_entry_past_the_reference_table_is_refused() {
        let mut table = Table {
            entries: vec![Entry {
                reference: 3,
                best: Best {
                    length: 1,
                    job: Reverse(0),
                },
            }],
            ..Table::default()
        };
        assert_eq!(
            table.settle(&[Box::from("a.png")]),
            Err(IndexOverflow::Dangling { value: 3 })
        );
    }

    #[test]
    fn a_tree_whose_slot_count_overflows_is_refused() {
        assert_eq!(slot_count(7), Ok(14));
        assert_eq!(
            slot_count(usize::MAX),
            Err(IndexOverflow::Slot { value: usize::MAX })
        );
    }
}

#[cfg(test)]
mod partition_tests {
    use std::cmp::{Ordering, Reverse};

    use super::{Best, Entry, Table};

    struct Lcg(u64);

    impl Lcg {
        fn draw(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn letter(&mut self) -> char {
            match self.draw() & 3 {
                0 => 'a',
                1 => 'b',
                2 => '/',
                _ => '.',
            }
        }

        fn word(&mut self) -> String {
            let length = self.draw() & 7;
            (0..length).map(|_| self.letter()).collect()
        }
    }

    fn sorted(words: impl IntoIterator<Item = String>) -> Vec<Box<str>> {
        let mut words: Vec<String> = words.into_iter().collect();
        words.sort_unstable_by(|left, right| left.bytes().rev().cmp(right.bytes().rev()));
        words.into_iter().map(String::into_boxed_str).collect()
    }

    fn table_over(keys: &[Box<str>]) -> Table {
        let entries = (0..keys.len())
            .map(|index| Entry {
                reference: u32::try_from(index).unwrap(),
                best: Best {
                    length: 0,
                    job: Reverse(0),
                },
            })
            .collect();
        Table {
            entries,
            ..Table::default()
        }
    }

    fn precedes(candidate: &str, probe: &str) -> bool {
        candidate.bytes().rev().cmp(probe.bytes().rev()) == Ordering::Less
    }

    fn assert_same_partition(keys: &[Box<str>], probe: &str) {
        let texts: Vec<&str> = keys.iter().map(AsRef::as_ref).collect();
        let expected = texts.partition_point(|candidate| precedes(candidate, probe));
        let found = table_over(keys)
            .partition_point(keys, |candidate| precedes(candidate, probe))
            .unwrap();
        assert_eq!(found, expected, "probe {probe:?} over {texts:?}");
    }

    #[test]
    fn an_empty_table_partitions_at_zero() {
        assert_same_partition(&sorted(Vec::new()), "");
        assert_same_partition(&sorted(Vec::new()), "a");
    }

    #[test]
    fn a_table_wholly_before_the_probe_partitions_at_its_length() {
        assert_same_partition(&sorted(["a", "b", "ab"].map(String::from)), "z");
        assert_same_partition(&sorted(["a", "b", "ab"].map(String::from)), "c");
    }

    #[test]
    fn a_table_wholly_after_the_probe_partitions_at_zero() {
        assert_same_partition(&sorted(["a", "b", "ab"].map(String::from)), "");
        assert_same_partition(&sorted(["a", "b", "ab"].map(String::from)), "0");
    }

    #[test]
    fn duplicate_keys_partition_before_the_first_of_their_run() {
        let keys = sorted(["x", "x", "x", "y", "y"].map(String::from));
        for probe in ["w", "x", "y", "z"] {
            assert_same_partition(&keys, probe);
        }
    }

    #[test]
    fn random_tables_partition_like_the_standard_library() {
        let mut rng = Lcg(0x9e37_79b9_7f4a_7c15);
        for _ in 0..40 {
            let count = rng.draw() & 63;
            let keys = sorted((0..count).map(|_| rng.word()));
            for _ in 0..30 {
                let probe = rng.word();
                assert_same_partition(&keys, &probe);
            }
        }
    }
}
