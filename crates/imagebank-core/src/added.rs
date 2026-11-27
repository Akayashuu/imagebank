use serde::Serialize;

use crate::entry::Entry;
use crate::import::secrets::Redaction;

/// An entry as stored, with the secrets its generation lost on the way in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Added {
    /// The entry as stored.
    #[serde(flatten)]
    pub entry: Entry,
    /// Keys dropped and values redacted from the generation, counts only.
    pub redaction: Redaction,
}
