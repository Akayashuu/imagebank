use std::mem;

use axum::body::Bytes;

enum Received {
    Nothing,
    One(Bytes),
    Joined(Vec<u8>),
    Pieces { chunks: Vec<Bytes>, total: usize },
}

pub(super) struct PartAssembly {
    capacity_hint: Option<usize>,
    received: Received,
}

impl PartAssembly {
    pub(super) fn new(capacity_hint: Option<usize>) -> Self {
        Self {
            capacity_hint,
            received: Received::Nothing,
        }
    }

    pub(super) fn push(&mut self, chunk: Bytes) {
        self.received = match mem::replace(&mut self.received, Received::Nothing) {
            Received::Nothing => Received::One(chunk),
            Received::One(first) => self.second_chunk(first, chunk),
            Received::Joined(mut joined) => {
                joined.extend_from_slice(&chunk);
                Received::Joined(joined)
            }
            Received::Pieces { mut chunks, total } => {
                let total = total.saturating_add(chunk.len());
                chunks.push(chunk);
                Received::Pieces { chunks, total }
            }
        };
    }

    fn second_chunk(&self, first: Bytes, second: Bytes) -> Received {
        let received = first.len().saturating_add(second.len());
        let mut joined = Vec::new();
        let reserved = self
            .capacity_hint
            .is_some_and(|hint| joined.try_reserve_exact(hint.max(received)).is_ok());
        if reserved {
            joined.extend_from_slice(&first);
            joined.extend_from_slice(&second);
            Received::Joined(joined)
        } else {
            Received::Pieces {
                chunks: vec![first, second],
                total: received,
            }
        }
    }

    pub(super) fn finish(self) -> Bytes {
        match self.received {
            Received::Nothing => Bytes::new(),
            Received::One(whole) => whole,
            Received::Joined(joined) => Bytes::from(joined),
            Received::Pieces { chunks, total } => join_exact(&chunks, total),
        }
    }
}

fn join_exact(chunks: &[Bytes], total: usize) -> Bytes {
    let mut joined = Vec::with_capacity(total);
    for chunk in chunks {
        joined.extend_from_slice(chunk);
    }
    Bytes::from(joined)
}

#[cfg(test)]
mod tests;
