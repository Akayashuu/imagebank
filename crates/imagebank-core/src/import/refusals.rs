use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{ImportFailure, ImportReport};

const NAMED_PER_REFUSAL: usize = 100;

#[derive(Default)]
pub(super) struct Refusals {
    by_reason: BTreeMap<String, Tally>,
}

#[derive(Default)]
struct Tally {
    named: usize,
    unnamed: usize,
}

impl Refusals {
    pub(super) fn record(&mut self, report: &mut ImportReport, path: PathBuf, reason: String) {
        let tally = self.by_reason.entry(reason.clone()).or_default();
        if tally.named < NAMED_PER_REFUSAL {
            tally.named = tally.named.saturating_add(1);
            report.failures.push(ImportFailure { path, reason });
        } else {
            tally.unnamed = tally.unnamed.saturating_add(1);
        }
    }

    pub(super) fn summarize(self, report: &mut ImportReport, manifest_path: &Path) {
        for (reason, tally) in self.by_reason {
            if tally.unnamed > 0 {
                report.failures.push(ImportFailure {
                    path: manifest_path.to_path_buf(),
                    reason: format!(
                        "{} more images are refused for the same reason and not named one by one: {reason}",
                        tally.unnamed
                    ),
                });
            }
        }
    }
}
