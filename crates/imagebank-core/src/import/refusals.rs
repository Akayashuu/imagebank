use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{ImportFailure, ImportReport};

const NAMED_PER_IMPORT: usize = 100;

#[derive(Default)]
pub(super) struct Refusals {
    images: BTreeMap<String, Tally>,
    jobs: Tally,
}

#[derive(Default)]
struct Tally {
    named: usize,
    unnamed: usize,
    first_unnamed: Option<PathBuf>,
}

impl Tally {
    fn name_or_count(&mut self, report: &mut ImportReport, path: PathBuf, reason: String) {
        if self.named < NAMED_PER_IMPORT {
            self.named = self.named.saturating_add(1);
            report.failures.push(ImportFailure { path, reason });
        } else {
            self.unnamed = self.unnamed.saturating_add(1);
            self.first_unnamed.get_or_insert(path);
        }
    }
}

impl Refusals {
    pub(super) fn record_image(&mut self, report: &mut ImportReport, path: PathBuf, reason: String) {
        self.images
            .entry(reason.clone())
            .or_default()
            .name_or_count(report, path, reason);
    }

    pub(super) fn record_job(&mut self, report: &mut ImportReport, path: PathBuf, reason: String) {
        self.jobs.name_or_count(report, path, reason);
    }

    pub(super) fn summarize(self, report: &mut ImportReport) {
        for (reason, tally) in self.images {
            if let Some(path) = tally.first_unnamed {
                report.failures.push(ImportFailure {
                    path,
                    reason: format!(
                        "{} more images are refused for the same reason and not named one by one: {reason}",
                        tally.unnamed
                    ),
                });
            }
        }
        if let Some(path) = self.jobs.first_unnamed {
            report.failures.push(ImportFailure {
                path,
                reason: format!(
                    "{} more job problems are not named one by one in this import",
                    self.jobs.unnamed
                ),
            });
        }
    }
}
