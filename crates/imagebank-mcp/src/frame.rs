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

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENTED_LIMIT: usize = 1_048_576;

    fn frame_of(bytes: &[u8]) -> (Frame, Vec<u8>) {
        let mut input = io::Cursor::new(bytes.to_vec());
        let mut line = Vec::new();
        let frame = read_frame(&mut input, &mut line).unwrap();
        (frame, line)
    }

    fn message_of_len(length: usize) -> Vec<u8> {
        vec![b'a'; length]
    }

    #[test]
    fn a_message_of_exactly_the_limit_is_accepted_with_its_newline() {
        let mut bytes = message_of_len(DOCUMENTED_LIMIT);
        bytes.push(b'\n');
        let (frame, line) = frame_of(&bytes);
        assert_eq!(frame, Frame::Message);
        assert_eq!(line.len(), bytes.len());
    }

    #[test]
    fn a_message_of_exactly_the_limit_is_accepted_at_end_of_input() {
        let bytes = message_of_len(DOCUMENTED_LIMIT);
        assert_eq!(frame_of(&bytes).0, Frame::Message);
    }

    #[test]
    fn a_message_one_byte_over_the_limit_is_overlong_with_its_newline() {
        let mut bytes = message_of_len(DOCUMENTED_LIMIT + 1);
        bytes.push(b'\n');
        let (frame, line) = frame_of(&bytes);
        assert_eq!(frame, Frame::Overlong);
        assert_eq!(line, Vec::<u8>::new());
    }

    #[test]
    fn a_message_one_byte_over_the_limit_is_overlong_at_end_of_input() {
        let bytes = message_of_len(DOCUMENTED_LIMIT + 1);
        assert_eq!(frame_of(&bytes).0, Frame::Overlong);
    }

    #[test]
    fn an_overlong_message_leaves_the_next_one_readable() {
        let mut bytes = message_of_len(DOCUMENTED_LIMIT + 5);
        bytes.extend_from_slice(b"\n{\"next\":1}\n");
        let mut input = io::Cursor::new(bytes);
        let mut line = Vec::new();
        assert_eq!(read_frame(&mut input, &mut line).unwrap(), Frame::Overlong);
        assert_eq!(read_frame(&mut input, &mut line).unwrap(), Frame::Message);
        assert_eq!(line, b"{\"next\":1}\n");
    }
}
