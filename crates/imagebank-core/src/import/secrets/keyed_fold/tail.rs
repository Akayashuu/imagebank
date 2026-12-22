use std::array;

const TAIL: usize = 27;

const PLURALS: [&str; 3] = ["", "s", "es"];

const ASCII: usize = 128;

pub(super) struct Spellings {
    by_ascii_ending: [Vec<String>; ASCII],
    others: Vec<String>,
}

impl Spellings {
    pub(super) fn new(words: impl IntoIterator<Item = String>) -> Self {
        let mut spellings = Self {
            by_ascii_ending: array::from_fn(|_| Vec::new()),
            others: Vec::new(),
        };
        for word in words {
            let Some(last) = word.chars().next_back() else {
                continue;
            };
            let group = spellings
                .by_ascii_ending
                .get_mut(position(last))
                .unwrap_or(&mut spellings.others);
            if !group.contains(&word) {
                group.push(word);
            }
        }
        spellings
    }

    fn ending_like(&self, last: char) -> &[String] {
        self.by_ascii_ending.get(position(last)).unwrap_or(&self.others)
    }
}

fn position(character: char) -> usize {
    usize::try_from(u32::from(character)).unwrap_or(ASCII)
}

#[derive(Clone, Copy, Default)]
pub(super) struct FoldedTail {
    pub(super) total: usize,
    tail: [char; TAIL],
}

impl FoldedTail {
    pub(super) fn push(&mut self, character: char) {
        if let Some(slot) = self.tail.get_mut(self.total % TAIL) {
            *slot = character;
        }
        self.total = self.total.saturating_add(1);
    }

    pub(super) fn is_held_whole(&self) -> bool {
        self.total <= TAIL
    }

    pub(super) fn back_by(&self, back: usize) -> Option<char> {
        let index = self.total.checked_sub(back.saturating_add(1))?;
        self.tail.get(index % TAIL).copied()
    }

    pub(super) fn candidates<'words>(
        &self,
        words: &'words [&'words str],
    ) -> impl Iterator<Item = &'words str> {
        let last = self.back_by(0);
        words
            .iter()
            .copied()
            .filter(move |word| last.is_some_and(|last| word.ends_with(last)))
    }

    pub(super) fn ends_with(&self, word: &str) -> bool {
        self.ends_with_before(word, 0)
    }

    fn ends_with_before(&self, word: &str, trailing: usize) -> bool {
        word.chars()
            .rev()
            .enumerate()
            .all(|(back, expected)| self.back_by(back.saturating_add(trailing)) == Some(expected))
            && word.chars().count().saturating_add(trailing) <= TAIL
    }

    pub(super) fn any_run_of(&self, words: &Spellings, mut check: impl FnMut(usize) -> bool) -> bool {
        self.lengths_before(words, 0)
            .any(|last| check(last) || self.lengths_before(words, last).any(&mut check))
    }

    fn lengths_before(&self, words: &Spellings, trailing: usize) -> impl Iterator<Item = usize> {
        self.back_by(trailing)
            .into_iter()
            .flat_map(|last| words.ending_like(last))
            .filter(move |word| self.ends_with_before(word, trailing))
            .map(move |word| word.chars().count().saturating_add(trailing))
    }

    pub(super) fn holds_a_name_glued_before(
        &self,
        names: &[&str],
        trailing: usize,
        last_word: usize,
    ) -> bool {
        self.plurals_before(trailing)
            .filter(|after| *after < last_word)
            .any(|after| names.iter().any(|name| self.ends_with_before(name, after)))
    }

    pub(super) fn is_only_a_name_before(&self, names: &[&str], trailing: usize) -> bool {
        self.plurals_before(trailing).any(|after| {
            names.iter().any(|name| {
                self.ends_with_before(name, after) && name.chars().count().saturating_add(after) == self.total
            })
        })
    }

    fn plurals_before(&self, trailing: usize) -> impl Iterator<Item = usize> {
        PLURALS
            .iter()
            .filter(move |plural| self.ends_with_before(plural, trailing))
            .map(move |plural| plural.chars().count().saturating_add(trailing))
    }

    pub(super) fn is(&self, word: &str) -> bool {
        self.ends_with(word) && self.total == word.chars().count()
    }
}
