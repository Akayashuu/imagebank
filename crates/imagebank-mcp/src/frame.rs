use std::io::{self, BufRead, Read};

pub(crate) const MAX_MESSAGE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    Message,
    Overlong,
    End,
}

pub(crate) fn read_frame(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Frame> {
    line.clear();
    let read = input
        .by_ref()
        .take(MAX_MESSAGE_BYTES.saturating_add(1))
        .read_until(b'\n', line)?;
    if read == 0 {
        return Ok(Frame::End);
    }
    if line.ends_with(b"\n") || u64::try_from(read).unwrap_or(u64::MAX) <= MAX_MESSAGE_BYTES {
        return Ok(Frame::Message);
    }
    input.skip_until(b'\n')?;
    line.clear();
    Ok(Frame::Overlong)
}
