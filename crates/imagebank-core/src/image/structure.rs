use std::array;
use std::cmp::Ordering;
use std::sync::LazyLock;

use thiserror::Error;

use super::{ImageFormat, PNG_MAGIC};

#[cfg(test)]
mod tests;

const PNG_HEADER_LENGTH: usize = 13;

static CRC_TABLE: LazyLock<[u32; 256]> = LazyLock::new(|| {
    array::from_fn(|index| {
        let seed = u32::try_from(index).unwrap_or(0);
        (0..8).fold(seed, |value, _| {
            if value & 1 == 1 {
                0xedb8_8320 ^ (value >> 1)
            } else {
                value >> 1
            }
        })
    })
});

pub(super) fn crc32(parts: &[&[u8]]) -> u32 {
    let table = &*CRC_TABLE;
    let crc = parts
        .iter()
        .flat_map(|part| part.iter())
        .fold(u32::MAX, |crc, &byte| {
            let [low, ..] = (crc ^ u32::from(byte)).to_le_bytes();
            let entry = table.get(usize::from(low)).copied().unwrap_or(0);
            (crc >> 8) ^ entry
        });
    !crc
}

/// What is wrong with the layout of a file whose header is recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum StructureFault {
    /// A block does not follow the format.
    #[error("a block does not follow the format")]
    Malformed,
    /// A block's CRC-32 does not match its contents.
    #[error("a block's checksum does not match its contents")]
    Checksum,
    /// The file ends before its last block.
    #[error("it ends before the image does")]
    Truncated,
    /// Bytes follow the image's end marker.
    #[error("bytes follow its end marker")]
    Trailing,
}

pub(super) fn verify(format: ImageFormat, bytes: &[u8]) -> Result<(), StructureFault> {
    Walk::verify(format, bytes)
}

struct Walk<'bytes> {
    bytes: &'bytes [u8],
    position: usize,
}

impl<'bytes> Walk<'bytes> {
    fn verify(format: ImageFormat, bytes: &'bytes [u8]) -> Result<(), StructureFault> {
        let mut walk = Self { bytes, position: 0 };
        match format {
            ImageFormat::Png => walk.png(),
            ImageFormat::Jpeg => walk.jpeg(),
            ImageFormat::Gif => walk.gif(),
            ImageFormat::Webp => walk.webp(),
        }
    }

    fn take(&mut self, count: usize) -> Result<&'bytes [u8], StructureFault> {
        let end = self
            .position
            .checked_add(count)
            .ok_or(StructureFault::Truncated)?;
        let taken = self
            .bytes
            .get(self.position..end)
            .ok_or(StructureFault::Truncated)?;
        self.position = end;
        Ok(taken)
    }

    fn array<const COUNT: usize>(&mut self) -> Result<[u8; COUNT], StructureFault> {
        <[u8; COUNT]>::try_from(self.take(COUNT)?)
            .ok()
            .ok_or(StructureFault::Truncated)
    }

    fn byte(&mut self) -> Result<u8, StructureFault> {
        let [byte] = self.array::<1>()?;
        Ok(byte)
    }

    fn peek(&self) -> Result<u8, StructureFault> {
        self.bytes
            .get(self.position)
            .copied()
            .ok_or(StructureFault::Truncated)
    }

    fn u16_be(&mut self) -> Result<usize, StructureFault> {
        Ok(usize::from(u16::from_be_bytes(self.array()?)))
    }

    fn u32_be(&mut self) -> Result<u32, StructureFault> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn u32_le(&mut self) -> Result<u32, StructureFault> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn finish(&self) -> Result<(), StructureFault> {
        if self.position == self.bytes.len() {
            Ok(())
        } else {
            Err(StructureFault::Trailing)
        }
    }

    fn png(&mut self) -> Result<(), StructureFault> {
        self.take(PNG_MAGIC.len())?;
        let mut header = true;
        let mut has_data = false;
        loop {
            let length = usize::try_from(self.u32_be()?)
                .ok()
                .ok_or(StructureFault::Malformed)?;
            let kind = self.array::<4>()?;
            if header && (kind != *b"IHDR" || length != PNG_HEADER_LENGTH) {
                return Err(StructureFault::Malformed);
            }
            header = false;
            let data = self.take(length)?;
            let stored = self.u32_be()?;
            if crc32(&[&kind, data]) != stored {
                return Err(StructureFault::Checksum);
            }
            match &kind {
                b"IDAT" => has_data = true,
                b"IEND" if length != 0 || !has_data => return Err(StructureFault::Malformed),
                b"IEND" => return self.finish(),
                _ => {}
            }
        }
    }

    fn jpeg(&mut self) -> Result<(), StructureFault> {
        self.take(2)?;
        loop {
            match self.marker()? {
                0xd9 => return self.finish(),
                0x01 | 0xd0..=0xd8 => {}
                0xda => {
                    self.segment()?;
                    self.scan()?;
                }
                _ => self.segment()?,
            }
        }
    }

    fn marker(&mut self) -> Result<u8, StructureFault> {
        if self.byte()? != 0xff {
            return Err(StructureFault::Malformed);
        }
        loop {
            let code = self.byte()?;
            if code != 0xff {
                return Ok(code);
            }
        }
    }

    fn segment(&mut self) -> Result<(), StructureFault> {
        let body = self.u16_be()?.checked_sub(2).ok_or(StructureFault::Malformed)?;
        self.take(body)?;
        Ok(())
    }

    fn scan(&mut self) -> Result<(), StructureFault> {
        loop {
            if self.byte()? != 0xff {
                continue;
            }
            match self.peek()? {
                0x00 | 0xd0..=0xd7 | 0xff => {}
                _ => {
                    self.position = self.position.saturating_sub(1);
                    return Ok(());
                }
            }
        }
    }

    fn gif(&mut self) -> Result<(), StructureFault> {
        self.take(6)?;
        let [_, _, _, _, screen_packed, _, _] = self.array::<7>()?;
        self.color_table(screen_packed)?;
        loop {
            match self.byte()? {
                0x21 => {
                    self.byte()?;
                    self.blocks()?;
                }
                0x2c => {
                    let [_, _, _, _, _, _, _, _, packed] = self.array::<9>()?;
                    self.color_table(packed)?;
                    self.byte()?;
                    self.blocks()?;
                }
                0x3b => return self.finish(),
                _ => return Err(StructureFault::Malformed),
            }
        }
    }

    fn color_table(&mut self, packed: u8) -> Result<(), StructureFault> {
        if packed & 0x80 == 0 {
            return Ok(());
        }
        let exponent = u32::from(packed & 0x07).saturating_add(1);
        let size = 2usize
            .checked_pow(exponent)
            .and_then(|entries| entries.checked_mul(3))
            .ok_or(StructureFault::Malformed)?;
        self.take(size)?;
        Ok(())
    }

    fn blocks(&mut self) -> Result<(), StructureFault> {
        loop {
            let size = self.byte()?;
            if size == 0 {
                return Ok(());
            }
            self.take(usize::from(size))?;
        }
    }

    fn webp(&mut self) -> Result<(), StructureFault> {
        self.take(4)?;
        let declared = usize::try_from(self.u32_le()?)
            .ok()
            .ok_or(StructureFault::Malformed)?;
        let total = declared.checked_add(8).ok_or(StructureFault::Malformed)?;
        match total.cmp(&self.bytes.len()) {
            Ordering::Less => Err(StructureFault::Trailing),
            Ordering::Greater => Err(StructureFault::Truncated),
            Ordering::Equal => Ok(()),
        }
    }
}
