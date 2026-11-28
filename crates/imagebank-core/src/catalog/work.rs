use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::StatementStatus;
use rusqlite::trace::TraceEvent;

#[derive(Debug, Default)]
pub(crate) struct QueryWork {
    statements: AtomicU64,
    steps: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkDone {
    pub(crate) statements: u64,
    pub(crate) steps: u64,
}

impl QueryWork {
    pub(super) fn record(&self, event: &TraceEvent<'_>) {
        if let TraceEvent::Profile(statement, _) = event {
            let steps = u64::try_from(statement.get_status(StatementStatus::VmStep)).unwrap_or(0);
            self.statements.fetch_add(1, Ordering::Relaxed);
            self.steps.fetch_add(steps, Ordering::Relaxed);
        }
    }

    pub(crate) fn done(&self) -> WorkDone {
        WorkDone {
            statements: self.statements.load(Ordering::Relaxed),
            steps: self.steps.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn since(&self, start: WorkDone) -> WorkDone {
        let now = self.done();
        WorkDone {
            statements: now.statements.saturating_sub(start.statements),
            steps: now.steps.saturating_sub(start.steps),
        }
    }
}
