//! A PNG with a valid layout and checksums, for the import tests.

#[cfg(test)]
pub(crate) fn png(width: u32, height: u32, salt: u8) -> Vec<u8> {
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(png_chunk(*b"IHDR", &header));
    bytes.extend(png_chunk(*b"tEXt", &[b's', 0, salt]));
    bytes.extend(png_chunk(*b"IDAT", &[1]));
    bytes.extend(png_chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn png_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    let crc = kind.iter().chain(data).fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |value, _| {
            if value & 1 == 1 {
                (value >> 1) ^ 0xedb8_8320
            } else {
                value >> 1
            }
        })
    });
    bytes.extend_from_slice(&(!crc).to_be_bytes());
    bytes
}
