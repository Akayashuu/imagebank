use axum::body::Bytes;

use super::PartAssembly;

const CHUNK_BYTES: usize = 4096;
const CHUNK_COUNT: usize = 64;
const DECLARED_BODY: usize = CHUNK_BYTES * CHUNK_COUNT + 512;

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
fn a_chunked_part_keeps_at_most_one_chunk_besides_the_joined_buffer() {
    let mut sent = Vec::new();
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(Some(DECLARED_BODY));
    let mut peak_retained = 0;
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk.clone());
        sent.push(chunk);
        peak_retained = peak_retained.max(retained_bytes(&mut sent));
    }
    let total = CHUNK_BYTES * CHUNK_COUNT;
    assert!(
        peak_retained <= CHUNK_BYTES,
        "the assembly pinned {peak_retained} of {total} received bytes on top of its own buffer"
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
fn a_reservation_the_allocator_refuses_falls_back_to_joining_at_the_end() {
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(Some(usize::MAX));
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk);
    }
    assert_eq!(assembly.finish(), Bytes::from(expected));
}

#[test]
fn an_empty_part_is_empty() {
    assert!(PartAssembly::new(Some(DECLARED_BODY)).finish().is_empty());
}
