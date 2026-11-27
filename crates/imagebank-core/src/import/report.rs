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
    /// Files that look like images but are not, up to 1000 listed.
    pub failures: Vec<ImportFailure>,
    /// Refusals past the 1000 listed in `failures`, counted and not listed.
    pub failures_omitted: u64,
    /// Cleanup that failed after rows were stored: the leftover blobs wait for `gc` (not a failure), up to 1000 listed.
    pub cleanup_failures: Vec<String>,
    /// Cleanup messages past the 1000 listed in `cleanup_failures`, counted and not listed.
    pub cleanup_failures_omitted: u64,
    /// Keys dropped outside the allowlist or redacted as secrets, counted for each manifest and image (not a failure), up to 1000 listed.
    pub dropped_keys: Vec<DroppedKeys>,
    /// Dropped-key records past the 1000 listed in `dropped_keys`, counted and not listed.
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
    pub(super) fn has_refusals(&self) -> bool {
        !self.failures.is_empty() || self.failures_omitted > 0
    }

    pub(super) fn refuse(&mut self, failure: ImportFailure) {
        keep(&mut self.failures, &mut self.failures_omitted, failure);
    }

    pub(super) fn leave_for_gc(&mut self, cleanup: String) {
        keep(
            &mut self.cleanup_failures,
            &mut self.cleanup_failures_omitted,
            cleanup,
        );
    }

    pub(super) fn drop_keys(&mut self, dropped: DroppedKeys) {
        keep(&mut self.dropped_keys, &mut self.dropped_keys_omitted, dropped);
    }
}

fn keep<T>(list: &mut Vec<T>, omitted: &mut u64, item: T) {
    if list.len() < MAX_LISTED {
        list.push(item);
    } else {
        *omitted = omitted.saturating_add(1);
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
}
