use std::io;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::call::ToolError;

/// The folders an MCP client may name in `bank_add` and `bank_import`; none by default.
#[derive(Debug, Clone, Default)]
pub struct AllowedRoots {
    roots: Vec<PathBuf>,
}

/// Why a folder given as an allowed root cannot be used.
#[derive(Debug, Error)]
pub enum RootError {
    /// The folder does not exist or cannot be resolved.
    #[error("cannot resolve the allowed folder `{}`", path.display())]
    Resolve {
        /// The path as it was given.
        path: PathBuf,
        /// Why it cannot be resolved.
        #[source]
        source: io::Error,
    },
    /// The path exists but is not a folder.
    #[error("the allowed path `{}` is not a folder", path.display())]
    NotAFolder {
        /// The path, resolved.
        path: PathBuf,
    },
}

impl AllowedRoots {
    /// Resolves each folder, following its links, so later checks compare real locations.
    ///
    /// # Errors
    ///
    /// Returns [`RootError`] when a folder does not exist or is not a folder.
    pub fn new(folders: Vec<PathBuf>) -> Result<Self, RootError> {
        let roots = folders
            .into_iter()
            .map(|folder| resolve_root(&folder))
            .collect::<Result<_, _>>()?;
        Ok(Self { roots })
    }

    pub(crate) fn relative(&self, resolved: &Path) -> PathBuf {
        self.roots
            .iter()
            .find_map(|root| resolved.strip_prefix(root).ok())
            .map_or_else(
                || resolved.file_name().map(PathBuf::from).unwrap_or_default(),
                Path::to_path_buf,
            )
    }

    pub(crate) fn admit(&self, path: &Path) -> Result<PathBuf, ToolError> {
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(ToolError::Outside);
        }
        let resolved = path.canonicalize().map_err(|_missing| ToolError::Outside)?;
        if self.roots.iter().any(|root| resolved.starts_with(root)) {
            Ok(resolved)
        } else {
            Err(ToolError::Outside)
        }
    }
}

fn resolve_root(path: &Path) -> Result<PathBuf, RootError> {
    let resolved = path.canonicalize().map_err(|source| RootError::Resolve {
        path: path.to_path_buf(),
        source,
    })?;
    if resolved.is_dir() {
        Ok(resolved)
    } else {
        Err(RootError::NotAFolder { path: resolved })
    }
}
