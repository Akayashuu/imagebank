use std::mem;

use axum::body::Bytes;

const RESERVED_PER_RECEIVED: usize = 2;

enum Received {
    Nothing,
    Pieces { chunks: Vec<Bytes>, total: usize },
    Joined(Vec<u8>),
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
            Received::Nothing => Received::Pieces {
                total: chunk.len(),
                chunks: vec![chunk],
            },
            Received::Pieces { mut chunks, total } => {
                let total = total.saturating_add(chunk.len());
                chunks.push(chunk);
                self.joined_once_affordable(chunks, total)
            }
            Received::Joined(mut joined) => {
                joined.extend_from_slice(&chunk);
                Received::Joined(joined)
            }
        };
    }

    fn joined_once_affordable(&self, chunks: Vec<Bytes>, total: usize) -> Received {
        let affordable = total.saturating_mul(RESERVED_PER_RECEIVED);
        let capacity = match self.capacity_hint {
            Some(hint) if hint <= affordable => hint.max(total),
            Some(_) | None => return Received::Pieces { chunks, total },
        };
        let mut joined = Vec::new();
        if joined.try_reserve_exact(capacity).is_err() {
            return Received::Pieces { chunks, total };
        }
        for chunk in &chunks {
            joined.extend_from_slice(chunk);
        }
        Received::Joined(joined)
    }

    pub(super) fn finish(self) -> Bytes {
        match self.received {
            Received::Nothing => Bytes::new(),
            Received::Pieces { mut chunks, total } => match chunks.len() {
                1 => chunks.pop().unwrap_or_default(),
                _ => join_exact(&chunks, total),
            },
            Received::Joined(joined) => Bytes::from(joined),
        }
    }
}

#[cfg(test)]
impl PartAssembly {
    fn received(&self) -> usize {
        match &self.received {
            Received::Nothing => 0,
            Received::Pieces { total, .. } => *total,
            Received::Joined(joined) => joined.len(),
        }
    }

    fn buffer_address(&self) -> Option<*const u8> {
        match &self.received {
            Received::Joined(joined) => Some(joined.as_ptr()),
            Received::Nothing | Received::Pieces { .. } => None,
        }
    }

    fn reserved(&self) -> usize {
        match &self.received {
            Received::Joined(joined) => joined.capacity(),
            Received::Nothing | Received::Pieces { .. } => 0,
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
