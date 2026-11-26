//! Helpers shared by the integration tests of the bank.

use imagebank_core::{Actor, Bank, Slug};
use tempfile::TempDir;

#[cfg(test)]
pub(crate) fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
pub(crate) fn slug(text: &str) -> Slug {
    text.parse().unwrap()
}

#[cfg(test)]
pub(crate) fn owner() -> Actor {
    "owner".parse().unwrap()
}

#[cfg(test)]
pub(crate) fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}
