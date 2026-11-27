use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::error::BankError;
use crate::file::{Entry, HeldRoot, Kind};

pub(super) struct Tree<'a> {
    root: &'a HeldRoot,
    folder: PathBuf,
}

impl<'a> Tree<'a> {
    pub(super) fn new(root: &'a HeldRoot, folder: &Path) -> Self {
        Self {
            root,
            folder: folder.to_path_buf(),
        }
    }

    pub(super) fn folder_name(&self) -> Option<&OsStr> {
        self.folder.file_name().or_else(|| self.root.path().file_name())
    }

    pub(super) fn entries(&self, relative: &Path) -> Result<Vec<Entry>, BankError> {
        self.root.entries(&self.folder.join(relative))
    }

    pub(super) fn kind(&self, relative: &Path) -> Result<Option<Kind>, BankError> {
        self.root.kind(&self.folder.join(relative))
    }

    pub(super) fn read(&self, relative: &Path, limit: u64) -> Result<Vec<u8>, BankError> {
        self.root.read(&self.folder.join(relative), limit)
    }
}
