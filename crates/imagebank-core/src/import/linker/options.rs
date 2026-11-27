use std::sync::Arc;

use serde_json::{Map, Value};

use crate::text::MAX_OPTIONS_BYTES;

pub(super) const MAX_JOB_OPTIONS_BYTES: usize = MAX_OPTIONS_BYTES;

#[derive(Debug)]
pub(super) enum JobOptions {
    Kept(Arc<Map<String, Value>>),
    TooLarge { bytes: usize },
}

impl JobOptions {
    pub(super) fn check(options: Map<String, Value>) -> Self {
        let bytes = serde_json::to_string(&options).map_or(usize::MAX, |text| text.len());
        if bytes > MAX_JOB_OPTIONS_BYTES {
            Self::TooLarge { bytes }
        } else {
            Self::Kept(Arc::new(options))
        }
    }
}
