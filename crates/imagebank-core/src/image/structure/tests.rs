use imagebank_test_support::{block, crc32 as crc32_bitwise};

use super::crc32;
use crate::image::fixture;
use crate::image::{ImageFormat, ImageInfo, StructureFault, UnsupportedImage};

fn well_formed() -> Vec<(ImageFormat, Vec<u8>)> {
    vec![
        (ImageFormat::Png, fixture::png(8, 4, 1)),
        (ImageFormat::Jpeg, fixture::jpeg(8, 4, 1)),
        (ImageFormat::Gif, fixture::gif(8, 4, 1)),
        (ImageFormat::Webp, fixture::webp(8, 4, 1)),
    ]
}

#[test]
fn a_well_formed_file_of_each_format_is_accepted() {
    for (format, bytes) in well_formed() {
        let info = ImageInfo::read(&bytes).unwrap();
        assert_eq!((info.format, info.width, info.height), (format, 8, 4));
    }
}

#[test]
fn bytes_after_the_end_marker_are_refused_for_each_format() {
    for (format, mut bytes) in well_formed() {
        bytes.extend_from_slice(b"\nAKIA secret");
        assert_eq!(
            ImageInfo::read(&bytes),
            Err(UnsupportedImage::Structure {
                format,
                reason: StructureFault::Trailing,
            })
        );
    }
}

#[test]
fn a_file_cut_short_is_refused_for_each_format() {
    for (format, mut bytes) in well_formed() {
        bytes.pop();
        assert_eq!(
            ImageInfo::read(&bytes),
            Err(UnsupportedImage::Structure {
                format,
                reason: StructureFault::Truncated,
            })
        );
    }
}

#[test]
fn a_gif_block_that_is_not_a_known_one_is_malformed() {
    let mut bytes = fixture::gif(8, 4, 1);
    if let Some(trailer) = bytes.last_mut() {
        *trailer = 0x55;
    }
    assert_eq!(
        ImageInfo::read(&bytes),
        Err(UnsupportedImage::Structure {
            format: ImageFormat::Gif,
            reason: StructureFault::Malformed,
        })
    );
}

fn ihdr() -> Vec<u8> {
    block(*b"IHDR", &[0, 0, 0, 8, 0, 0, 0, 4, 8, 6, 0, 0, 0])
}

fn png_of(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    for block in chunks {
        bytes.extend_from_slice(block);
    }
    bytes
}

fn assert_refused(bytes: &[u8], reason: StructureFault) {
    assert_eq!(
        ImageInfo::read(bytes),
        Err(UnsupportedImage::Structure {
            format: ImageFormat::Png,
            reason,
        })
    );
}

#[test]
fn the_test_crc_matches_the_published_value_of_an_empty_iend() {
    assert_eq!(crc32_bitwise(b"IEND", &[]), 0xae42_6082);
}

#[test]
fn the_block_crc_matches_the_published_check_values() {
    assert_eq!(crc32(&[b"123456789"]), 0xcbf4_3926);
    assert_eq!(crc32(&[b"IEND", &[]]), 0xae42_6082);
    assert_eq!(crc32(&[]), 0);
}

#[test]
fn the_block_crc_matches_the_bitwise_oracle_over_split_inputs() {
    let data: Vec<u8> = (0..4099_u32)
        .map(|index| u8::try_from(index.wrapping_mul(31) % 251).unwrap())
        .collect();
    for length in [0, 1, 7, 8, 9, 15, 16, 17, 63, 64, 65, 1000, 4099] {
        let slice = &data[..length];
        let split = length / 3;
        assert_eq!(
            crc32(&[&slice[..split], &slice[split..]]),
            crc32_bitwise(&slice[..split], &slice[split..]),
            "length {length}"
        );
    }
}

#[test]
fn a_png_with_a_header_data_and_an_end_is_accepted() {
    let bytes = png_of(&[ihdr(), block(*b"IDAT", &[1, 2, 3]), block(*b"IEND", &[])]);
    ImageInfo::read(&bytes).unwrap();
}

#[test]
fn a_png_block_whose_checksum_is_wrong_is_refused() {
    let mut data = block(*b"IDAT", &[1, 2, 3]);
    let last = data.len() - 1;
    data[last] ^= 0x01;
    let bytes = png_of(&[ihdr(), data, block(*b"IEND", &[])]);
    assert_refused(&bytes, StructureFault::Checksum);
}

#[test]
fn a_png_without_image_data_is_refused() {
    let bytes = png_of(&[ihdr(), block(*b"tEXt", b"salt\0x"), block(*b"IEND", &[])]);
    assert_refused(&bytes, StructureFault::Malformed);
}

#[test]
fn a_png_that_does_not_start_with_its_header_is_refused() {
    let bytes = png_of(&[block(*b"IDAT", &[1, 2, 3]), ihdr(), block(*b"IEND", &[])]);
    assert_refused(&bytes, StructureFault::Malformed);
}

#[test]
fn a_png_header_that_is_not_thirteen_bytes_is_refused() {
    let short = block(*b"IHDR", &[0, 0, 0, 8]);
    let bytes = png_of(&[short, block(*b"IDAT", &[1]), block(*b"IEND", &[])]);
    assert_refused(&bytes, StructureFault::Malformed);
}

#[test]
fn an_end_marker_that_carries_data_is_refused() {
    let bytes = png_of(&[ihdr(), block(*b"IDAT", &[1]), block(*b"IEND", &[0])]);
    assert_refused(&bytes, StructureFault::Malformed);
}
