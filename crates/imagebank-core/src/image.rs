use std::fmt;
use std::io;
use std::num::TryFromIntError;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

mod structure;

pub use structure::StructureFault;

/// The largest image the bank accepts, in bytes.
pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// The largest width or height the bank accepts, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 16_384;

/// The largest pixel count the bank accepts, in all.
pub const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;

const HASH_HEX_CHARS: usize = 64;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = b"\xff\xd8\xff";
const GIF87_MAGIC: &[u8] = b"GIF87a";
const GIF89_MAGIC: &[u8] = b"GIF89a";
const RIFF_MAGIC: &[u8] = b"RIFF";
const WEBP_MARK: &[u8] = b"WEBP";

/// The SHA-256 of an image's bytes, as 64 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ImageHash(String);

impl ImageHash {
    /// Hashes the given bytes.
    pub fn of(bytes: &[u8]) -> Self {
        Self::from_digest(&Sha256::digest(bytes))
    }

    pub(crate) fn of_reader(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut hasher = Sha256::new();
        io::copy(reader, &mut hasher)?;
        Ok(Self::from_digest(&hasher.finalize()))
    }

    fn from_digest(digest: &[u8]) -> Self {
        let hex = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .concat();
        Self(hex)
    }

    /// Borrows the hash as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first two hex digits, the name of the blob's directory.
    pub fn shard(&self) -> String {
        self.0.chars().take(2).collect()
    }
}

/// Why a piece of text is not an [`ImageHash`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("this is not a SHA-256: 64 lowercase hex digits are expected")]
pub struct InvalidHash;

impl FromStr for ImageHash {
    type Err = InvalidHash;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let is_hex = |character: char| character.is_ascii_digit() || matches!(character, 'a'..='f');
        if text.len() == HASH_HEX_CHARS && text.chars().all(is_hex) {
            Ok(Self(text.to_owned()))
        } else {
            Err(InvalidHash)
        }
    }
}

impl TryFrom<String> for ImageHash {
    type Error = InvalidHash;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<ImageHash> for String {
    fn from(hash: ImageHash) -> Self {
        hash.0
    }
}

impl fmt::Display for ImageHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The image formats the bank stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    /// Portable Network Graphics.
    Png,
    /// `WebP`, lossless or lossy.
    Webp,
    /// Graphics Interchange Format.
    Gif,
    /// JPEG.
    Jpeg,
}

impl ImageFormat {
    /// The file extension blobs of this format carry.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Jpeg => "jpeg",
        }
    }

    /// The media type to serve the bytes with.
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
            Self::Jpeg => "image/jpeg",
        }
    }

    /// Recognises the format from the first bytes of a file.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(PNG_MAGIC) {
            Some(Self::Png)
        } else if bytes.starts_with(JPEG_MAGIC) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(GIF87_MAGIC) || bytes.starts_with(GIF89_MAGIC) {
            Some(Self::Gif)
        } else if bytes.starts_with(RIFF_MAGIC) && bytes.get(8..12) == Some(WEBP_MARK) {
            Some(Self::Webp)
        } else {
            None
        }
    }

    /// Whether a file name carries an extension of a stored format.
    pub fn has_image_extension(file_name: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        [".png", ".webp", ".gif", ".jpg", ".jpeg"]
            .iter()
            .any(|extension| lower.ends_with(extension))
    }
}

impl fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

impl FromStr for ImageFormat {
    type Err = UnsupportedImage;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "png" => Ok(Self::Png),
            "webp" => Ok(Self::Webp),
            "gif" => Ok(Self::Gif),
            "jpeg" => Ok(Self::Jpeg),
            _ => Err(UnsupportedImage::Format),
        }
    }
}

/// What the bank knows of an image from its bytes alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageInfo {
    /// The SHA-256 of the bytes.
    pub hash: ImageHash,
    /// The format read from the header.
    pub format: ImageFormat,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Size in bytes.
    pub bytes: u64,
}

impl ImageInfo {
    /// Reads the format and the dimensions from the header and hashes the bytes.
    ///
    /// # Errors
    ///
    /// Returns [`UnsupportedImage`] when the bytes are too large, are not
    /// PNG, `WebP`, GIF or JPEG, carry no readable dimensions, or declare
    /// dimensions above [`MAX_IMAGE_SIDE`] or [`MAX_IMAGE_PIXELS`].
    pub fn read(bytes: &[u8]) -> Result<Self, UnsupportedImage> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(UnsupportedImage::TooLarge { bytes: bytes.len() });
        }
        let format = ImageFormat::sniff(bytes).ok_or(UnsupportedImage::Format)?;
        structure::verify(format, bytes).map_err(|reason| UnsupportedImage::Structure { format, reason })?;
        let size = imagesize::blob_size(bytes).map_err(|_unreadable| UnsupportedImage::Header)?;
        let width = u32::try_from(size.width)?;
        let height = u32::try_from(size.height)?;
        if width == 0 || height == 0 {
            return Err(UnsupportedImage::ZeroSize { width, height });
        }
        if !within_pixel_limits(width, height) {
            return Err(UnsupportedImage::TooManyPixels { width, height });
        }
        Ok(Self {
            hash: ImageHash::of(bytes),
            format,
            width,
            height,
            bytes: u64::try_from(bytes.len())?,
        })
    }
}

fn within_pixel_limits(width: u32, height: u32) -> bool {
    width <= MAX_IMAGE_SIDE
        && height <= MAX_IMAGE_SIDE
        && u64::from(width)
            .checked_mul(u64::from(height))
            .is_some_and(|pixels| pixels <= MAX_IMAGE_PIXELS)
}

/// Why some bytes are not an image the bank stores.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UnsupportedImage {
    /// The bytes are larger than [`MAX_IMAGE_BYTES`].
    #[error("the image holds {bytes} bytes, the bank takes at most {MAX_IMAGE_BYTES}")]
    TooLarge {
        /// Size of the refused bytes.
        bytes: usize,
    },
    /// The header is not one of the stored formats.
    #[error("the bytes are not a PNG, WebP, GIF or JPEG image")]
    Format,
    /// The header is recognised but cannot be read.
    #[error("the image header cannot be read")]
    Header,
    /// The layout of the file breaks its format.
    #[error("the {format} file is malformed: {reason}")]
    Structure {
        /// The format the header declares.
        format: ImageFormat,
        /// What is wrong with the layout.
        reason: StructureFault,
    },
    /// The dimensions do not fit the bank's types.
    #[error("the image dimensions are out of range")]
    Dimensions(#[from] TryFromIntError),
    /// The header declares no pixels: a width or a height of zero.
    #[error("the image has no pixels: {width}x{height}")]
    ZeroSize {
        /// The declared width.
        width: u32,
        /// The declared height.
        height: u32,
    },
    /// The header declares a side or a pixel count above the limits.
    #[error(
        "the image is {width}x{height}, the bank takes at most {MAX_IMAGE_SIDE} pixels a side and {MAX_IMAGE_PIXELS} pixels in all"
    )]
    TooManyPixels {
        /// The declared width.
        width: u32,
        /// The declared height.
        height: u32,
    },
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::structure;

    pub(crate) fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(chunk(*b"IHDR", &[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]));
        bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
        bytes.extend(chunk(*b"IDAT", &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]));
        bytes.extend(chunk(*b"IEND", &[]));
        bytes
    }

    pub(crate) fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(&kind);
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(&structure::crc32(&[&kind, data]).to_be_bytes());
        bytes
    }

    pub(crate) fn gif(width: u8, height: u8, salt: u8) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&[width, 0, height, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0x21, 0xfe, 1, salt, 0]);
        bytes.extend_from_slice(&[0x2c, 0, 0, 0, 0, width, 0, height, 0, 0]);
        bytes.extend_from_slice(&[2, 1, 0x44, 0, 0x3b]);
        bytes
    }

    pub(crate) fn jpeg(width: u8, height: u8, salt: u8) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        bytes.extend_from_slice(&[0xff, 0xc0, 0, 11, 8, 0, height, 0, width, 1, 1, 0x11, 0]);
        bytes.extend_from_slice(&[0xff, 0xfe, 0, 3, salt]);
        bytes.extend_from_slice(&[0xff, 0xda, 0, 8, 1, 1, 0, 0, 0x3f, 0]);
        bytes.extend_from_slice(&[0x12, 0x34, 0xff, 0xd9]);
        bytes
    }

    pub(crate) fn webp(width: u8, height: u8, salt: u8) -> Vec<u8> {
        let mut payload = b"WEBP".to_vec();
        payload.extend_from_slice(b"VP8X");
        payload.extend_from_slice(&[10, 0, 0, 0, 0, 0, 0, 0]);
        payload.extend_from_slice(&[width.saturating_sub(1), 0, 0, height.saturating_sub(1), 0, 0]);
        payload.extend_from_slice(b"SALT");
        payload.extend_from_slice(&[2, 0, 0, 0, salt, 0]);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        bytes.extend(payload);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_header_is_refused_without_the_reader_text() {
        for bytes in [
            b"\xff\xd8\xff\xd9".as_slice(),
            b"\xff\xd8\xff\xc0\x00\x02\xff\xd9".as_slice(),
        ] {
            let message = ImageInfo::read(bytes).unwrap_err().to_string();
            assert_eq!(message, "the image header cannot be read");
        }
    }

    #[test]
    fn a_refused_hash_is_refused_without_echoing_it() {
        let text = "z".repeat(10_240);
        let message = text.parse::<ImageHash>().unwrap_err().to_string();
        assert!(message.len() < 200, "{} bytes", message.len());
        assert!(!message.contains(&text));
    }

    #[test]
    fn a_png_header_gives_its_format_and_size() {
        let info = ImageInfo::read(&fixture::png(32, 16, 0)).unwrap();
        assert_eq!((info.format, info.width, info.height), (ImageFormat::Png, 32, 16));
        assert_eq!(info.hash.as_str().len(), 64);
        assert_eq!(info.hash.shard().len(), 2);
    }

    #[test]
    fn the_hash_of_known_bytes_is_the_published_sha256() {
        assert_eq!(
            ImageHash::of(b"abc").as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn text_is_not_an_image() {
        assert_eq!(ImageInfo::read(b"hello world"), Err(UnsupportedImage::Format));
    }

    #[test]
    fn the_same_bytes_hash_the_same_and_parse_back() {
        let first = ImageHash::of(b"abc");
        assert_eq!(
            first.as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(first.as_str().parse::<ImageHash>().unwrap(), first);
        "ABC".parse::<ImageHash>().unwrap_err();
    }

    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(fixture::chunk(*b"IHDR", &header));
        bytes.extend(fixture::chunk(*b"IDAT", &[1]));
        bytes.extend(fixture::chunk(*b"IEND", &[]));
        bytes
    }

    #[test]
    fn a_header_declaring_absurd_dimensions_is_refused() {
        for (width, height) in [
            (u32::MAX, u32::MAX),
            (16_385, 1),
            (MAX_IMAGE_SIDE, MAX_IMAGE_SIDE),
        ] {
            assert!(
                matches!(
                    ImageInfo::read(&png_header(width, height)),
                    Err(UnsupportedImage::TooManyPixels { .. })
                ),
                "{width}x{height} should be refused"
            );
        }
    }

    #[test]
    fn a_header_at_the_limits_is_accepted() {
        let info = ImageInfo::read(&png_header(MAX_IMAGE_SIDE, 4096)).unwrap();
        assert_eq!((info.width, info.height), (MAX_IMAGE_SIDE, 4096));
    }

    #[test]
    fn an_image_with_no_pixels_is_refused() {
        assert!(matches!(
            ImageInfo::read(&fixture::png(0, 8, 1)),
            Err(UnsupportedImage::ZeroSize { width: 0, height: 8 })
        ));
        assert!(matches!(
            ImageInfo::read(&fixture::png(8, 0, 1)),
            Err(UnsupportedImage::ZeroSize { width: 8, height: 0 })
        ));
    }
}
