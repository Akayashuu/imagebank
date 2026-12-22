const TAIL: usize = 27;

const PLURALS: [&str; 3] = ["", "s", "es"];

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
        let length = word.chars().count().saturating_add(trailing);
        length <= TAIL
            && self.total >= length
            && word
                .chars()
                .rev()
                .enumerate()
                .all(|(back, expected)| self.back_by(back.saturating_add(trailing)) == Some(expected))
    }

    pub(super) fn any_run_of(&self, words: &[String], mut check: impl FnMut(usize) -> bool) -> bool {
        self.lengths_before(words, 0)
            .any(|last| check(last) || self.lengths_before(words, last).any(&mut check))
    }

    fn lengths_before(&self, words: &[String], trailing: usize) -> impl Iterator<Item = usize> {
        let last = self.back_by(trailing);
        words
            .iter()
            .filter(move |word| last.is_some_and(|last| word.ends_with(last)))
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
