use std::path::PathBuf;

use serde::Serialize;

pub(super) const MAX_LISTED: usize = 1000;

/// What an import did, or would do on a dry run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// Batches seen, one collection each.
    pub collections: u64,
    /// Images added, or that would be.
    pub added: u64,
    /// Added images linked to a job of their manifest.
    pub linked: u64,
    /// Images already in their collection under the same name.
    pub skipped: u64,
    /// Files that look like images but are not, sharing one budget of 1000 listed lines with the other lists.
    failures: Vec<ImportFailure>,
    /// Refusals past the shared 1000 listed lines, counted and not listed. A refusal displaces a listed dropped-key record when the budget is full.
    pub failures_omitted: u64,
    /// Cleanup that failed after rows were stored: the leftover blobs wait for `gc` (not a failure), sharing the 1000-line budget. A cleanup displaces a listed dropped-key record when the budget is full.
    pub cleanup_failures: Vec<String>,
    /// Cleanup messages past the shared 1000 listed lines, counted and not listed.
    pub cleanup_failures_omitted: u64,
    /// Keys dropped outside the allowlist or redacted as secrets, counted for each manifest and image (not a failure), sharing the 1000-line budget and yielding it to refusals and cleanup.
    pub dropped_keys: Vec<DroppedKeys>,
    /// Dropped-key records past the shared 1000 listed lines, or displaced by refusals and cleanup, counted and not listed.
    pub dropped_keys_omitted: u64,
}

/// A file the import could not take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportFailure {
    /// The file.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

/// How many keys were dropped and how many values redacted for one file, never their names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DroppedKeys {
    /// The manifest or image the keys were dropped for.
    pub path: PathBuf,
    /// Keys dropped outside the allowlist, with their values.
    pub dropped: u64,
    /// Values redacted as credentials, the keys kept.
    pub redacted: u64,
}

impl ImportReport {
    /// The refusals listed, at most 1000.
    pub fn failures(&self) -> &[ImportFailure] {
        &self.failures
    }

    pub(super) fn has_refusals(&self) -> bool {
        !self.failures().is_empty() || self.failures_omitted > 0
    }

    pub(super) fn refuse(&mut self, failure: ImportFailure) {
        self.displace_dropped_keys();
        if self.has_room() {
            self.failures.push(failure);
        } else {
            self.failures_omitted = self.failures_omitted.saturating_add(1);
        }
    }

    pub(super) fn leave_for_gc(&mut self, cleanup: String) {
        self.displace_dropped_keys();
        if self.has_room() {
            self.cleanup_failures.push(cleanup);
        } else {
            self.cleanup_failures_omitted = self.cleanup_failures_omitted.saturating_add(1);
        }
    }

    pub(super) fn drop_keys(&mut self, dropped: DroppedKeys) {
        if self.has_room() {
            self.dropped_keys.push(dropped);
        } else {
            self.dropped_keys_omitted = self.dropped_keys_omitted.saturating_add(1);
        }
    }

    fn displace_dropped_keys(&mut self) {
        if self.has_room() {
            return;
        }
        if self.dropped_keys.pop().is_some() {
            self.dropped_keys_omitted = self.dropped_keys_omitted.saturating_add(1);
        }
    }

    fn has_room(&self) -> bool {
        self.listed_lines() < MAX_LISTED
    }

    fn listed_lines(&self) -> usize {
        self.failures
            .len()
            .saturating_add(self.cleanup_failures.len())
            .saturating_add(self.dropped_keys.len())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{DroppedKeys, ImportFailure, ImportReport, MAX_LISTED};

    const FLOOD: usize = MAX_LISTED + 100;

    #[test]
    fn a_flood_of_cleanup_messages_lists_the_first_1000_and_counts_the_rest() {
        let mut report = ImportReport::default();
        for index in 0..FLOOD {
            report.leave_for_gc(format!("blob {index}: left for garbage collection"));
        }
        assert_eq!(report.cleanup_failures.len(), MAX_LISTED);
        assert_eq!(report.cleanup_failures_omitted, 100);
    }

    #[test]
    fn a_flood_of_dropped_key_records_lists_the_first_1000_and_counts_the_rest() {
        let mut report = ImportReport::default();
        for index in 0..FLOOD {
            report.drop_keys(DroppedKeys {
                path: PathBuf::from(format!("batch/{index}.json")),
                dropped: 1,
                redacted: 0,
            });
        }
        assert_eq!(report.dropped_keys.len(), MAX_LISTED);
        assert_eq!(report.dropped_keys_omitted, 100);
    }

    #[test]
    fn a_flood_of_refusals_lists_the_first_1000_and_counts_the_rest() {
        let mut report = ImportReport::default();
        for index in 0..FLOOD {
            report.refuse(ImportFailure {
                path: PathBuf::from(format!("batch/{index}.png")),
                reason: format!("refusal {index}"),
            });
        }
        assert_eq!(report.failures.len(), MAX_LISTED);
        assert_eq!(report.failures_omitted, 100);
        assert!(report.has_refusals());
        assert_eq!(
            report.failures.last().map(|failure| failure.reason.as_str()),
            Some("refusal 999")
        );
    }

    #[test]
    fn every_kind_of_line_shares_one_budget_of_1000_named_lines() {
        let mut report = ImportReport::default();
        for index in 0..400 {
            report.refuse(ImportFailure {
                path: PathBuf::from(format!("batch/{index}.png")),
                reason: format!("refusal {index}"),
            });
        }
        for index in 0..400 {
            report.leave_for_gc(format!("blob {index}: left for garbage collection"));
        }
        for index in 0..400 {
            report.drop_keys(DroppedKeys {
                path: PathBuf::from(format!("batch/{index}.json")),
                dropped: 1,
                redacted: 0,
            });
        }
        assert_eq!(report.failures.len(), 400);
        assert_eq!(report.cleanup_failures.len(), 400);
        assert_eq!(report.dropped_keys.len(), 200);
        assert_eq!(report.failures_omitted, 0);
        assert_eq!(report.cleanup_failures_omitted, 0);
        assert_eq!(report.dropped_keys_omitted, 200);
    }

    #[test]
    fn refusals_after_a_flood_of_dropped_keys_are_all_named() {
        let mut report = ImportReport::default();
        for index in 0..1500 {
            report.drop_keys(DroppedKeys {
                path: PathBuf::from(format!("batch/{index}.json")),
                dropped: 1,
                redacted: 0,
            });
        }
        for index in 0..5 {
            report.refuse(ImportFailure {
                path: PathBuf::from(format!("late/{index}.png")),
                reason: format!("refusal {index}"),
            });
        }
        assert_eq!(report.failures.len(), 5);
        assert_eq!(report.failures_omitted, 0);
        assert_eq!(report.dropped_keys.len(), MAX_LISTED - 5);
        assert_eq!(report.dropped_keys_omitted, 505);
    }
}
