use std::fs::{self, TryLockError};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{open_private, refused};

pub(crate) const GC_LOCK_FILE: &str = "gc.lock";
const LOCK_POLL: Duration = Duration::from_millis(20);

#[derive(Debug)]
pub(crate) struct LockAnchor {
    _pinned: fs::File,
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl LockAnchor {
    pub(crate) fn pin(root: &Path) -> Result<Self, BankError> {
        let path = root.join(GC_LOCK_FILE);
        let pinned = open_private(&path, FileAction::Lock)?;
        let metadata = pinned
            .metadata()
            .map_err(BankError::io(FileAction::Lock, &path))?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            path,
            _pinned: pinned,
        })
    }

    fn open(&self) -> Result<fs::File, BankError> {
        let file = open_private(&self.path, FileAction::Lock)?;
        self.ensure_same(&file)?;
        Ok(file)
    }

    fn ensure_same(&self, file: &fs::File) -> Result<(), BankError> {
        let opened = file
            .metadata()
            .map_err(BankError::io(FileAction::Lock, &self.path))?;
        let named = fs::symlink_metadata(&self.path).map_err(BankError::io(FileAction::Lock, &self.path))?;
        if self.is(&opened) && self.is(&named) {
            Ok(())
        } else {
            Err(refused(&self.path, Refusal::Replaced))
        }
    }

    fn is(&self, metadata: &fs::Metadata) -> bool {
        metadata.dev() == self.device && metadata.ino() == self.inode
    }
}

pub(crate) fn lock_shared_within(anchor: &LockAnchor, wait: Duration) -> Result<fs::File, BankError> {
    acquire(anchor, wait, fs::File::try_lock_shared)
}

pub(crate) fn lock_exclusive_within(anchor: &LockAnchor, wait: Duration) -> Result<fs::File, BankError> {
    acquire(anchor, wait, fs::File::try_lock)
}

fn acquire(
    anchor: &LockAnchor,
    wait: Duration,
    attempt: fn(&fs::File) -> Result<(), TryLockError>,
) -> Result<fs::File, BankError> {
    let file = anchor.open()?;
    let started = Instant::now();
    loop {
        match attempt(&file) {
            Ok(()) => {
                anchor.ensure_same(&file)?;
                return Ok(file);
            }
            Err(TryLockError::WouldBlock) if started.elapsed() < wait => thread::sleep(LOCK_POLL),
            Err(TryLockError::WouldBlock) => return Err(BankError::Held { waited: wait }),
            Err(TryLockError::Error(source)) => {
                return Err(BankError::Io {
                    action: FileAction::Lock,
                    path: anchor.path.clone(),
                    source,
                });
            }
        }
    }
}
