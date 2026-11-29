use std::iter;

const SLOTS: usize = 1024;

const SLOT_MASK: u32 = 1023;

pub(super) struct CharacterMemo<T> {
    slots: Vec<Option<(char, T)>>,
}

impl<T: Clone> CharacterMemo<T> {
    pub(super) fn new() -> Self {
        Self {
            slots: iter::repeat_with(|| None).take(SLOTS).collect(),
        }
    }

    pub(super) fn reading(&mut self, character: char, compute: impl FnOnce(char) -> T) -> T {
        let slot = usize::try_from(u32::from(character) & SLOT_MASK)
            .ok()
            .and_then(|index| self.slots.get_mut(index));
        let Some(slot) = slot else {
            return compute(character);
        };
        if let Some((known, value)) = slot.as_ref()
            && *known == character
        {
            return value.clone();
        }
        let value = compute(character);
        *slot = Some((character, value.clone()));
        value
    }
}
