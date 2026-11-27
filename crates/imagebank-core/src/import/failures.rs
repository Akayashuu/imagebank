use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{ImportFailure, ImportReport};

const NAMED_PER_IMPORT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    LinkNotFollowed,
    OutsideBatch,
    BatchName,
    NotUtf8,
    InvalidManifest,
    JobNotLinked,
    JobRefused,
    ImageRefused,
    ConfusableName,
    LinkOverflow,
    UnreadableImage,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::LinkNotFollowed => "link not followed",
            Self::OutsideBatch => "image outside a batch folder",
            Self::BatchName => "batch folder name",
            Self::NotUtf8 => "file name not UTF-8",
            Self::InvalidManifest => "invalid manifest",
            Self::JobNotLinked => "job not used to link images",
            Self::JobRefused => "job refused",
            Self::ImageRefused => "image refused by its job",
            Self::ConfusableName => "confusable name",
            Self::LinkOverflow => "link index overflow",
            Self::UnreadableImage => "unreadable image",
        }
    }
}

pub(super) struct Pending {
    pub(super) kind: Kind,
    pub(super) failure: ImportFailure,
}

#[derive(Default)]
pub(super) struct Failures {
    named: usize,
    uncounted: BTreeMap<Kind, Tally>,
}

#[derive(Default)]
struct Tally {
    count: usize,
    first_path: Option<PathBuf>,
}

impl Failures {
    pub(super) fn push(&mut self, report: &mut ImportReport, kind: Kind, path: PathBuf, reason: String) {
        if self.named < NAMED_PER_IMPORT {
            self.named = self.named.saturating_add(1);
            report.failures.push(ImportFailure { path, reason });
            return;
        }
        let tally = self.uncounted.entry(kind).or_default();
        tally.count = tally.count.saturating_add(1);
        tally.first_path.get_or_insert(path);
    }

    pub(super) fn push_failure(&mut self, report: &mut ImportReport, kind: Kind, failure: ImportFailure) {
        self.push(report, kind, failure.path, failure.reason);
    }

    pub(super) fn summarize(self, report: &mut ImportReport) {
        for (kind, tally) in self.uncounted {
            if let Some(path) = tally.first_path {
                report.failures.push(ImportFailure {
                    path,
                    reason: format!(
                        "{} more failures of kind \"{}\" are not named one by one in this import",
                        tally.count,
                        kind.label()
                    ),
                });
            }
        }
    }
}
