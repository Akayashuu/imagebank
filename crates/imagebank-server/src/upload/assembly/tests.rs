use std::io;
use std::time::Duration;

use axum::body::{Body, BodyDataStream, Bytes};
use futures_util::stream::{self, StreamExt};

use super::{PartAssembly, RESERVED_PER_RECEIVED};
use crate::progress::{BodyBudget, PrepaidBytes, Prepayment, paced};

const CHUNK_BYTES: usize = 4096;
const CHUNK_COUNT: usize = 64;
const DECLARED_BODY: usize = CHUNK_BYTES * CHUNK_COUNT + 512;
const CLAIMED_BODY: usize = 40 * 1024 * 1024;

fn budgeted(hint: usize) -> PartAssembly {
    let prepayment = Prepayment::new(BodyBudget::new(), PrepaidBytes::default());
    PartAssembly::new(Some(hint), Some(prepayment))
}

#[test]
fn a_refused_prepay_reserves_no_buffer() {
    let refusing = Prepayment::new(BodyBudget::limited_to(0), PrepaidBytes::default());
    let mut assembly = PartAssembly::new(Some(DECLARED_BODY), Some(refusing));
    for index in 0..CHUNK_COUNT {
        assembly.push(numbered_chunk(index));
    }
    assert_eq!(
        assembly.reservations, 0,
        "a prepay refused by the budget still reserved a buffer"
    );
    assert_eq!(assembly.reserved(), 0);
}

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
    let mut assembly = budgeted(DECLARED_BODY);
    assembly.push(chunk.clone());
    let part = assembly.finish().unwrap().bytes;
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
    let mut assembly = budgeted(DECLARED_BODY);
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
    assert_eq!(assembly.finish().unwrap().bytes, Bytes::from(expected));
}

#[test]
fn a_part_without_a_declared_length_is_still_joined_whole() {
    let mut expected = Vec::new();
    let mut assembly = PartAssembly::new(None, None);
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk);
    }
    assert_eq!(assembly.finish().unwrap().bytes, Bytes::from(expected));
}

#[test]
fn a_declared_length_the_part_never_approaches_is_joined_at_the_end() {
    let mut expected = Vec::new();
    let mut assembly = budgeted(usize::MAX);
    for index in 0..CHUNK_COUNT {
        let chunk = numbered_chunk(index);
        expected.extend_from_slice(&chunk);
        assembly.push(chunk);
    }
    assert_eq!(assembly.reserved(), 0, "a length beyond reach is reserved anyway");
    assert_eq!(assembly.finish().unwrap().bytes, Bytes::from(expected));
}

#[test]
fn a_chunked_part_is_copied_once_into_one_buffer_of_the_declared_length() {
    let mut assembly = budgeted(DECLARED_BODY);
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
    let part = assembly.finish().unwrap().bytes;
    let finish_copies = usize::from(Some(&part.as_ptr()) != buffers.last());
    assert_eq!(
        finish_copies, 0,
        "finishing copied the part {finish_copies} more time(s)"
    );
}

#[test]
fn an_empty_part_is_empty() {
    assert!(budgeted(DECLARED_BODY).finish().unwrap().bytes.is_empty());
}

#[test]
fn a_part_never_reserves_more_than_twice_the_bytes_it_received() {
    let mut assembly = budgeted(CLAIMED_BODY);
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

const STALL_BUDGET: usize = 1024 * 1024;
const STALL_DECLARED: usize = 320 * 1024;
const STALL_SENT_CHUNKS: usize = STALL_DECLARED / 2 / CHUNK_BYTES + 1;
const STALL_CONNECTIONS: usize = 12;

struct StalledUpload {
    body: BodyDataStream,
    assembly: PartAssembly,
}

impl StalledUpload {
    fn new(bodies: &BodyBudget) -> Self {
        Self::sending(bodies, STALL_SENT_CHUNKS)
    }

    fn sending(bodies: &BodyBudget, chunk_count: usize) -> Self {
        let prepaid = PrepaidBytes::default();
        let chunks = (0..chunk_count).map(|index| Ok::<_, io::Error>(numbered_chunk(index)));
        let body = Body::from_stream(stream::iter(chunks));
        let paced = paced(
            body,
            Duration::from_secs(60),
            bodies.clone(),
            prepaid.clone(),
            None,
        );
        Self {
            body: paced.into_data_stream(),
            assembly: PartAssembly::new(
                Some(STALL_DECLARED),
                Some(Prepayment::new(bodies.clone(), prepaid)),
            ),
        }
    }

    async fn receive_one(&mut self) -> bool {
        match self.body.next().await {
            Some(Ok(chunk)) => {
                self.assembly.push(chunk);
                true
            }
            Some(Err(_)) | None => false,
        }
    }
}

#[tokio::test]
async fn half_sent_stalled_parts_never_commit_beyond_the_body_budget() {
    let bodies = BodyBudget::limited_to(STALL_BUDGET);
    let mut uploads: Vec<StalledUpload> = (0..STALL_CONNECTIONS)
        .map(|_| StalledUpload::new(&bodies))
        .collect();
    let mut peak = 0;
    for _ in 0..STALL_SENT_CHUNKS {
        let mut alive = Vec::new();
        for mut upload in uploads {
            if upload.receive_one().await {
                alive.push(upload);
            }
        }
        uploads = alive;
        peak = peak.max(
            uploads
                .iter()
                .map(|upload| upload.assembly.committed())
                .sum::<usize>(),
        );
    }
    assert!(!uploads.is_empty(), "no upload got through to compare");
    assert!(
        peak <= STALL_BUDGET,
        "{} stalled uploads committed {peak} bytes against a {STALL_BUDGET} byte budget",
        uploads.len()
    );
}

#[tokio::test]
async fn the_bytes_that_fill_a_prepaid_buffer_are_not_charged_again() {
    let bodies = BodyBudget::limited_to(STALL_DECLARED);
    let chunk_count = STALL_DECLARED / CHUNK_BYTES;
    let mut upload = StalledUpload::sending(&bodies, chunk_count);
    let mut received = 0;
    while upload.receive_one().await {
        received += 1;
    }
    assert_eq!(
        received, chunk_count,
        "a body that exactly fills the budget was refused after {received} of {chunk_count} chunks"
    );
    assert_eq!(upload.assembly.reserved(), STALL_DECLARED);
}
