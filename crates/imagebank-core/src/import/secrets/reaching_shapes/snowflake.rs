use std::ops::RangeInclusive;

const STANDARD_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const SNOWFLAKE_DIGITS: RangeInclusive<usize> = 17..=20;

pub(super) struct EncodedSnowflake<'text>(&'text str);

impl<'text> EncodedSnowflake<'text> {
    pub(super) const fn of_token(first_part: &'text str) -> Self {
        Self(first_part)
    }

    pub(super) fn is_a_snowflake(&self) -> bool {
        self.decoded().is_some_and(|bytes| {
            SNOWFLAKE_DIGITS.contains(&bytes.len()) && bytes.iter().all(u8::is_ascii_digit)
        })
    }

    fn decoded(&self) -> Option<Vec<u8>> {
        let mut bytes = Vec::with_capacity(self.0.len());
        let (mut buffer, mut bits) = (0_u32, 0_u32);
        for symbol in self.0.bytes() {
            buffer = (buffer.checked_shl(6)? | sextet(symbol)?) & 0x3FFF;
            bits = bits.checked_add(6)?;
            if bits >= 8 {
                bits = bits.checked_sub(8)?;
                bytes.push(u8::try_from(buffer.checked_shr(bits)? & 0xFF).ok()?);
            }
        }
        Some(bytes)
    }
}

fn sextet(symbol: u8) -> Option<u32> {
    let standard = match symbol {
        b'-' => b'+',
        b'_' => b'/',
        other => other,
    };
    STANDARD_ALPHABET
        .iter()
        .position(|candidate| *candidate == standard)
        .and_then(|position| u32::try_from(position).ok())
}

#[cfg(test)]
#[test]
fn a_base64_snowflake_decodes_to_its_digits() {
    assert!(EncodedSnowflake::of_token("MTA5NzQ2NzM2NjU0NzgwODI2Nw").is_a_snowflake());
    assert!(!EncodedSnowflake::of_token("Nightcityskylineposter2wide").is_a_snowflake());
}
