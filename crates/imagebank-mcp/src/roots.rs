use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use imagebank_core::{BankError, HeldRoot};
use thiserror::Error;

use crate::call::ToolError;

/// The folders an MCP client may name in `bank_add` and `bank_import`; none by default.
#[derive(Debug, Clone, Default)]
pub struct AllowedRoots {
    roots: Vec<Arc<HeldRoot>>,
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
    /// The folder resolves but cannot be held open.
    #[error("cannot hold the allowed folder `{}` open", path.display())]
    Hold {
        /// The path, resolved.
        path: PathBuf,
        /// Why it cannot be held open.
        #[source]
        source: BankError,
    },
}

pub(crate) struct Admitted {
    root: Arc<HeldRoot>,
    relative: PathBuf,
}

impl Admitted {
    pub(crate) fn read_image(&self) -> Result<Vec<u8>, BankError> {
        self.root.read_image(&self.relative)
    }

    pub(crate) fn root(&self) -> &HeldRoot {
        &self.root
    }

    pub(crate) fn relative(&self) -> &Path {
        &self.relative
    }
}

impl AllowedRoots {
    /// Resolves each folder and holds it open, so later checks compare real locations.
    ///
    /// # Errors
    ///
    /// Returns [`RootError`] when a folder does not exist, is not a folder, or cannot be held open.
    pub fn new(folders: Vec<PathBuf>) -> Result<Self, RootError> {
        let roots = folders
            .into_iter()
            .map(|folder| resolve_root(&folder).map(Arc::new))
            .collect::<Result<_, _>>()?;
        Ok(Self { roots })
    }

    pub(crate) fn admit(&self, path: &Path) -> Result<Admitted, ToolError> {
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(ToolError::Outside);
        }
        let resolved = path.canonicalize().map_err(|_missing| ToolError::Outside)?;
        self.roots
            .iter()
            .find_map(|root| {
                resolved.strip_prefix(root.path()).ok().map(|relative| Admitted {
                    root: Arc::clone(root),
                    relative: relative.to_path_buf(),
                })
            })
            .ok_or(ToolError::Outside)
    }
}

fn resolve_root(path: &Path) -> Result<HeldRoot, RootError> {
    let resolved = path.canonicalize().map_err(|source| RootError::Resolve {
        path: path.to_path_buf(),
        source,
    })?;
    if !resolved.is_dir() {
        return Err(RootError::NotAFolder { path: resolved });
    }
    HeldRoot::open(&resolved).map_err(|source| RootError::Hold {
        path: resolved,
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use imagebank_core::{BankError, Refusal};

    use super::AllowedRoots;

    #[test]
    fn a_file_read_after_its_folder_is_swapped_for_a_link_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let allowed = base.path().join("allowed");
        let outside = base.path().join("outside");
        fs::create_dir_all(allowed.join("sub")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(allowed.join("sub").join("casino.png"), b"inside").unwrap();
        fs::write(outside.join("casino.png"), b"outside").unwrap();
        let roots = AllowedRoots::new(vec![allowed.clone()]).unwrap();
        let admitted = roots.admit(&allowed.join("sub").join("casino.png")).unwrap();
        fs::rename(allowed.join("sub"), allowed.join("moved")).unwrap();
        symlink(&outside, allowed.join("sub")).unwrap();
        let outcome = admitted.read_image();
        assert!(matches!(
            outcome,
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ));
    }
}
