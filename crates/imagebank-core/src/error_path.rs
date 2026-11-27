use std::fmt;
use std::path::{Path, PathBuf};

/// A path an error names: the full path for a log, and the path a client may read.
///
/// A new value shows only the file name, so an error that is not rebased
/// cannot name a directory. [`BankError::rebased`] shows the path relative to
/// the root the operation works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorPath {
    full: PathBuf,
    shown: PathBuf,
}

impl ErrorPath {
    pub(crate) fn as_typed(path: PathBuf) -> Self {
        Self {
            shown: path.clone(),
            full: path,
        }
    }

    /// The path as the system knows it, for the server's or a tool's own log.
    #[must_use]
    pub fn full(&self) -> &Path {
        &self.full
    }

    pub(crate) fn rebased(self, base: &Path, root: &Path) -> Self {
        let shown = match self.full.strip_prefix(base) {
            Ok(relative) if relative.as_os_str().is_empty() => root.to_path_buf(),
            Ok(relative) => relative.to_path_buf(),
            Err(_) => self.shown,
        };
        Self {
            full: self.full,
            shown,
        }
    }
}

impl From<PathBuf> for ErrorPath {
    fn from(full: PathBuf) -> Self {
        let shown = full.file_name().map_or_else(|| PathBuf::from("."), PathBuf::from);
        Self { full, shown }
    }
}

impl fmt::Display for ErrorPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.shown.display())
    }
}
