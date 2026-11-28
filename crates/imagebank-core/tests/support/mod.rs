//! Helpers shared by the integration tests of the bank.

use imagebank_core::{Actor, Bank, Slug};
use imagebank_test_support::TestPng;
use tempfile::TempDir;

#[cfg(test)]
pub(crate) fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    TestPng::new(u32::from(width), u32::from(height))
        .salted(salt)
        .finish()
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
