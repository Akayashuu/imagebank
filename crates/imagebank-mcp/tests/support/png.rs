//! A salted PNG with a valid layout and checksums, for the MCP tests.

use imagebank_test_support::TestPng;

#[cfg(test)]
pub(crate) fn png(salt: u8) -> Vec<u8> {
    TestPng::new(16, 16).salted(salt).finish()
}
