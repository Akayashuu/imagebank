use unicode_normalization::UnicodeNormalization;
use unicode_security::skeleton;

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
    skeleton(&casefold(name)).collect()
}
