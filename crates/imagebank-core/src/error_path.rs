use std::fmt;
use std::path::{Path, PathBuf};

/// A path an error names, as the client may read it.
///
/// A new value shows only the file name, so an error that is not rebased
/// cannot name a directory. [`BankError::rebased`] shows the path relative to
/// the root the operation works in. An absolute path is never shown: only its
/// last component is.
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

impl ErrorPath {
    pub(crate) fn client_view_of(path: &Path) -> &Path {
        if !path.has_root() {
            return path;
        }
        path.components()
            .next_back()
            .map_or_else(|| Path::new("."), |last| Path::new(last.as_os_str()))
    }

    fn client_view(&self) -> &Path {
        Self::client_view_of(&self.shown)
    }
}

impl fmt::Display for ErrorPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.client_view().display())
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::ErrorPath;

    #[test]
    fn a_typed_absolute_path_shows_only_its_last_component() {
        let typed = ErrorPath::as_typed(PathBuf::from("/srv/host-secret/out"));
        assert_eq!(typed.to_string(), "out");
    }

    #[test]
    fn a_typed_relative_path_shows_as_typed() {
        let typed = ErrorPath::as_typed(PathBuf::from("exports/out"));
        assert_eq!(typed.to_string(), "exports/out");
    }

    #[test]
    fn a_path_rebased_on_an_absolute_root_shows_only_its_last_component() {
        let base = Path::new("/srv/host-secret/allowed");
        let rebased = ErrorPath::from(base.to_path_buf()).rebased(base, base);
        assert_eq!(rebased.to_string(), "allowed");
    }

    #[test]
    fn a_typed_parent_of_an_absolute_path_shows_only_the_parent_marker() {
        let typed = ErrorPath::as_typed(PathBuf::from("/srv/host-secret/.."));
        assert_eq!(typed.to_string(), "..");
    }
}
