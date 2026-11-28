//! A PNG with a valid layout and checksums, for the import tests.

use imagebank_test_support::TestPng;

#[cfg(test)]
pub(crate) fn png(width: u32, height: u32, salt: u8) -> Vec<u8> {
    TestPng::new(width, height).salted(salt).finish()
}
