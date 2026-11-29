#[cfg(test)]
use std::cell::Cell;

use unicode_normalization::UnicodeNormalization;
use unicode_security::skeleton;

#[cfg(test)]
thread_local! {
    pub(crate) static SKELETON_CALLS: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn casefold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|character| if character == 'ς' { 'σ' } else { character })
        .collect()
}

pub(crate) fn collision_key(name: &str) -> String {
    casefold(&name.nfc().collect::<String>())
}

pub(crate) fn skeleton_of(name: &str) -> String {
    #[cfg(test)]
    SKELETON_CALLS.with(|calls| calls.set(calls.get().saturating_add(1)));
    skeleton(&casefold(name)).collect()
}
