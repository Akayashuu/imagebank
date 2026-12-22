const TAIL: usize = 20;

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

    pub(super) fn ends_with_a_compound(&self, words: &[&str], field: &str) -> bool {
        let trailing = field.chars().count();
        self.ends_with(field) && words.iter().any(|word| self.ends_with_before(word, trailing))
    }

    pub(super) fn is_a_compound(&self, words: &[&str], field: &str) -> bool {
        let trailing = field.chars().count();
        self.ends_with(field)
            && words.iter().any(|word| {
                self.ends_with_before(word, trailing)
                    && self.total == word.chars().count().saturating_add(trailing)
            })
    }

    pub(super) fn ends_inside_a_word_with(&self, field: &str) -> bool {
        self.ends_with(field) && self.total > field.chars().count()
    }

    pub(super) fn is(&self, word: &str) -> bool {
        self.ends_with(word) && self.total == word.chars().count()
    }
}
