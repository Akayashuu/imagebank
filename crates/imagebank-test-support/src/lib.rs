//! Samples the tests of every image bank crate share: valid PNG files, and one
//! error of every kind built from a host path and OS text, with the check that
//! a reply carries neither.
//!
//! The checksum is computed bit by bit, apart from the bank's own code, so a
//! file built here also checks the bank's reading of it.
//!
//! ```
//! use imagebank_test_support::TestPng;
//!
//! let first = TestPng::new(16, 16).salted(1).finish();
//! let second = TestPng::new(16, 16).salted(2).finish();
//! assert_ne!(first, second);
//! assert!(first.starts_with(b"\x89PNG\r\n\x1a\n"));
//! ```

mod coverage;
mod host_text;
mod samples;

pub use host_text::HostText;
pub use samples::{ErrorSamples, SampleError};

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const CRC_POLYNOMIAL: u32 = 0xedb8_8320;

/// A PNG under construction: its signature, its header block and the blocks added after it.
#[derive(Debug, Clone)]
pub struct TestPng {
    bytes: Vec<u8>,
}

impl TestPng {
    /// Starts a PNG of these dimensions, 8-bit RGBA.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut bytes = SIGNATURE.to_vec();
        bytes.extend(block(*b"IHDR", &header));
        Self { bytes }
    }

    /// Adds a block of this kind and data.
    #[must_use]
    pub fn block(mut self, kind: [u8; 4], data: &[u8]) -> Self {
        self.bytes.extend(block(kind, data));
        self
    }

    /// Adds a text block carrying the salt, so two salts give two files and two hashes.
    #[must_use]
    pub fn salted(self, salt: u8) -> Self {
        self.block(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt])
    }

    /// Ends the file with a one-byte data block and the end block.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.finish_with_data(&[1])
    }

    /// Ends the file with a data block of these bytes and the end block.
    #[must_use]
    pub fn finish_with_data(self, data: &[u8]) -> Vec<u8> {
        self.block(*b"IDAT", data).block(*b"IEND", &[]).bytes
    }
}

/// One PNG block: its length, its kind, its data and its checksum.
///
/// A data longer than `u32::MAX` bytes is announced as `u32::MAX`.
#[must_use]
pub fn block(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let mut bytes = length.to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&kind, data).to_be_bytes());
    bytes
}

/// The PNG checksum of a block kind followed by its data, computed bit by bit.
#[must_use]
pub fn crc32(kind: &[u8], data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in kind.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ CRC_POLYNOMIAL
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::{TestPng, crc32};

    #[test]
    fn the_checksum_matches_the_published_check_values() {
        assert_eq!(crc32(b"1234", b"56789"), 0xcbf4_3926);
        assert_eq!(crc32(b"IEND", &[]), 0xae42_6082);
    }

    #[test]
    fn a_file_carries_its_dimensions_in_its_header() {
        let bytes = TestPng::new(24, 12).finish();
        assert_eq!(bytes.get(16..24), Some(&[0, 0, 0, 24, 0, 0, 0, 12][..]));
        assert!(bytes.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]));
    }
}
