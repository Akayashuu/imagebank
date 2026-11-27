use axum::body::Bytes;

use super::{PartAssembly, RESERVED_PER_RECEIVED};

const CHUNK_BYTES: usize = 4096;
const CHUNK_COUNT: usize = 64;
const DECLARED_BODY: usize = CHUNK_BYTES * CHUNK_COUNT + 512;
const CLAIMED_BODY: usize = 40 * 1024 * 1024;

fn numbered_chunk(index: usize) -> Bytes {
    let fill = u8::try_from(index % 251).unwrap();
    Bytes::from(vec![fill; CHUNK_BYTES])
}

fn retained_bytes(sent: &mut [Bytes]) -> usize {
    sent.iter_mut()
        .filter(|chunk| !chunk.is_unique())
        .map(|chunk| chunk.len())
        .sum()
}

#[test]
fn a_single_chunk_part_is_handed_over_without_a_copy() {
    let chunk = numbered_chunk(7);
    let mut assembly = PartAssembly::new(Some(DECLARED_BODY));
    assembly.push(chunk.clone());
    let part = assembly.finish();
    let copies = usize::from(part.as_ptr() != chunk.as_ptr());
    assert_eq!(
        copies, 0,
        "a part that arrived in one chunk is copied {copies} time(s)"
    );
    assert_eq!(part, chunk);
}

#[test]
fn a_chunked_part_holds_no_more_than_its_declared_length() {
    let mut sent = Vec::new();
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(Some(DECLARED_BODY));
    let mut peak_held = 0;
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk.clone());
        sent.push(chunk);
        peak_held = peak_held.max(retained_bytes(&mut sent) + assembly.reserved());
    }
    assert!(
        peak_held <= DECLARED_BODY,
        "the assembly held {peak_held} bytes for a body declared at {DECLARED_BODY}"
    );
    assert_eq!(
        retained_bytes(&mut sent),
        0,
        "received chunks stay pinned after the join"
    );
    assert_eq!(assembly.finish(), Bytes::from(expected));
}

#[test]
fn a_part_without_a_declared_length_is_still_joined_whole() {
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(None);
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk);
    }
    assert_eq!(assembly.finish(), Bytes::from(expected));
}

#[test]
fn a_declared_length_the_part_never_approaches_is_joined_at_the_end() {
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(Some(usize::MAX));
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk);
    }
    assert_eq!(assembly.reserved(), 0, "a length beyond reach is reserved anyway");
    assert_eq!(assembly.finish(), Bytes::from(expected));
}

#[test]
fn a_chunked_part_is_copied_once_into_one_buffer_of_the_declared_length() {
    let mut assembly = PartAssembly::new(Some(DECLARED_BODY));
    let mut buffers = Vec::new();
    for index in 0..CHUNK_COUNT {
        assembly.push(numbered_chunk(index));
        if let Some(address) = assembly.buffer_address()
            && buffers.last() != Some(&address)
        {
            buffers.push(address);
            assert_eq!(
                assembly.reserved(),
                DECLARED_BODY,
                "the buffer is not the declared length"
            );
        }
    }
    assert_eq!(
        buffers.len(),
        1,
        "the part was moved across {} buffers",
        buffers.len()
    );
    let part = assembly.finish();
    let finish_copies = usize::from(Some(&part.as_ptr()) != buffers.last());
    assert_eq!(
        finish_copies, 0,
        "finishing copied the part {finish_copies} more time(s)"
    );
}

#[test]
fn an_empty_part_is_empty() {
    assert!(PartAssembly::new(Some(DECLARED_BODY)).finish().is_empty());
}

#[test]
fn a_part_never_reserves_more_than_twice_the_bytes_it_received() {
    let mut assembly = PartAssembly::new(Some(CLAIMED_BODY));
    let mut worst = (0, 0);
    for index in 0..CHUNK_COUNT {
        assembly.push(numbered_chunk(index));
        let (reserved, received) = (assembly.reserved(), assembly.received());
        if reserved > worst.0 {
            worst = (reserved, received);
        }
    }
    let (reserved, received) = worst;
    assert!(
        reserved <= RESERVED_PER_RECEIVED * received,
        "the part reserved {reserved} bytes after receiving {received}"
    );
}
