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
