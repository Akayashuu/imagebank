use std::mem;

use axum::body::Bytes;
use tokio::sync::OwnedSemaphorePermit;

use crate::progress::{BodyBudgetExceeded, Prepayment};

const RESERVED_PER_RECEIVED: usize = 2;

enum Received {
    Nothing,
    Pieces { chunks: Vec<Bytes>, total: usize },
    Joined(Vec<u8>),
}

pub(super) struct Part {
    pub(super) bytes: Bytes,
    pub(super) footprint: usize,
    pub(super) prepaid: Option<OwnedSemaphorePermit>,
}

impl Part {
    pub(super) fn keep_prepaid_of(&mut self, earlier: Self) {
        self.prepaid = match (self.prepaid.take(), earlier.prepaid) {
            (Some(mut held), Some(earlier)) => {
                held.merge(earlier);
                Some(held)
            }
            (held, earlier) => held.or(earlier),
        };
    }
}

pub(super) struct PartAssembly {
    capacity_hint: Option<usize>,
    prepayment: Option<Prepayment>,
    prepaid: Option<OwnedSemaphorePermit>,
    received: Received,
    #[cfg(test)]
    reservations: usize,
}

impl PartAssembly {
    pub(super) fn new(capacity_hint: Option<usize>, prepayment: Option<Prepayment>) -> Self {
        Self {
            capacity_hint,
            prepayment,
            prepaid: None,
            received: Received::Nothing,
            #[cfg(test)]
            reservations: 0,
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

    fn joined_once_affordable(&mut self, chunks: Vec<Bytes>, total: usize) -> Received {
        let affordable = total.saturating_mul(RESERVED_PER_RECEIVED);
        let capacity = match self.capacity_hint {
            Some(hint) if hint <= affordable => hint.max(total),
            Some(_) | None => return Received::Pieces { chunks, total },
        };
        let Some(charge) = self
            .prepayment
            .as_ref()
            .and_then(|prepayment| prepayment.prepay(capacity.saturating_sub(total)))
        else {
            return Received::Pieces { chunks, total };
        };
        let mut joined = Vec::new();
        if joined.try_reserve_exact(capacity).is_err() {
            return Received::Pieces { chunks, total };
        }
        #[cfg(test)]
        self.count_reservation();
        self.prepaid = Some(charge.credited());
        for chunk in &chunks {
            joined.extend_from_slice(chunk);
        }
        Received::Joined(joined)
    }

    pub(super) fn finish(mut self) -> Result<Part, BodyBudgetExceeded> {
        let prepaid = self.settled_prepayment()?;
        let (bytes, footprint) = match self.received {
            Received::Nothing => (Bytes::new(), 0),
            Received::Pieces { mut chunks, total } => match chunks.len() {
                1 => (chunks.pop().unwrap_or_default(), total),
                _ => (join_exact(&chunks, total), total),
            },
            Received::Joined(joined) => {
                let footprint = joined.capacity();
                (Bytes::from(joined), footprint)
            }
        };
        Ok(Part {
            bytes,
            footprint,
            prepaid,
        })
    }

    fn settled_prepayment(&mut self) -> Result<Option<OwnedSemaphorePermit>, BodyBudgetExceeded> {
        let Some(mut prepaid) = self.prepaid.take() else {
            return Ok(None);
        };
        if let (Some(prepayment), Received::Joined(joined)) = (&self.prepayment, &self.received) {
            let unfilled_room = joined.capacity().saturating_sub(joined.len());
            if let Some(overdrawn) = prepayment.settle(unfilled_room)? {
                prepaid.merge(overdrawn);
            }
        }
        Ok(Some(prepaid))
    }
}

#[cfg(test)]
impl PartAssembly {
    fn count_reservation(&mut self) {
        self.reservations = self.reservations.saturating_add(1);
    }

    fn received(&self) -> usize {
        match &self.received {
            Received::Nothing => 0,
            Received::Pieces { total, .. } => *total,
            Received::Joined(joined) => joined.len(),
        }
    }

    fn reserved(&self) -> usize {
        match &self.received {
            Received::Joined(joined) => joined.capacity(),
            Received::Nothing | Received::Pieces { .. } => 0,
        }
    }

    fn committed(&self) -> usize {
        self.received().max(self.reserved())
    }

    fn buffer_address(&self) -> Option<*const u8> {
        match &self.received {
            Received::Joined(joined) => Some(joined.as_ptr()),
            Received::Nothing | Received::Pieces { .. } => None,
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
