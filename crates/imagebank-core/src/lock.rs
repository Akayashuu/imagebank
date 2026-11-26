use std::fs::{self, TryLockError};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, Mode, OFlags, open as open_directory, openat, statat};
use rustix::io::Errno;

use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_owned, open_error, open_private, refused};

pub(crate) const GC_LOCK_FILE: &str = "gc.lock";
const GC_INTENT_FILE: &str = "gc.intent";
const LOCK_POLL: Duration = Duration::from_millis(5);
const HANDOVER_GAP: Duration = Duration::from_millis(10);

static LIVE_ANCHORS: Mutex<Vec<(PathBuf, u64, u64)>> = Mutex::new(Vec::new());

#[derive(Debug)]
pub(crate) struct LockAnchor {
    root: OwnedFd,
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
        let directory = open_directory(
            root,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(lock_failure(root))?;
        let anchor = Self {
            root: directory,
            _pinned: pinned,
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
        };
        anchor.register()?;
        Ok(anchor)
    }

    fn register(&self) -> Result<(), BankError> {
        let mut live = LIVE_ANCHORS.lock().unwrap_or_else(PoisonError::into_inner);
        let split = live.iter().any(|(path, device, inode)| {
            *path == self.path && (*device, *inode) != (self.device, self.inode)
        });
        if split {
            return Err(refused(&self.path, Refusal::Replaced));
        }
        live.push((self.path.clone(), self.device, self.inode));
        Ok(())
    }

    fn open(&self) -> Result<fs::File, BankError> {
        let descriptor = openat(
            &self.root,
            GC_LOCK_FILE,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|errno| open_error(&self.path, FileAction::Lock, io::Error::from(errno)))?;
        let file = fs::File::from(descriptor);
        self.ensure_same(&file)?;
        Ok(file)
    }

    fn ensure_same(&self, file: &fs::File) -> Result<(), BankError> {
        let opened = file
            .metadata()
            .map_err(BankError::io(FileAction::Lock, &self.path))?;
        let named =
            statat(&self.root, GC_LOCK_FILE, AtFlags::SYMLINK_NOFOLLOW).map_err(lock_failure(&self.path))?;
        ensure_owned(&self.path, opened.uid())?;
        if self.is(opened.dev(), opened.ino()) && self.is(named.st_dev, named.st_ino) {
            Ok(())
        } else {
            Err(refused(&self.path, Refusal::Replaced))
        }
    }

    pub(crate) fn directory(&self) -> BorrowedFd<'_> {
        self.root.as_fd()
    }

    fn intent(&self) -> Result<(PathBuf, fs::File), BankError> {
        let path = self.path.with_file_name(GC_INTENT_FILE);
        let descriptor = openat(
            &self.root,
            GC_INTENT_FILE,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|errno| open_error(&path, FileAction::Lock, io::Error::from(errno)))?;
        let file = fs::File::from(descriptor);
        let opened = file.metadata().map_err(BankError::io(FileAction::Lock, &path))?;
        ensure_owned(&path, opened.uid())?;
        Ok((path, file))
    }

    fn announce_waiter(&self) -> Result<fs::File, BankError> {
        let (path, intent) = self.intent()?;
        intent
            .lock_shared()
            .map_err(BankError::io(FileAction::Lock, &path))?;
        Ok(intent)
    }

    fn writers_waiting(&self) -> Result<bool, BankError> {
        let (path, intent) = self.intent()?;
        match intent.try_lock() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(source)) => Err(BankError::Io {
                action: FileAction::Lock,
                path,
                source,
            }),
        }
    }

    fn is(&self, device: u64, inode: u64) -> bool {
        device == self.device && inode == self.inode
    }
}

impl Drop for LockAnchor {
    fn drop(&mut self) {
        let mut live = LIVE_ANCHORS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(position) = live.iter().position(|(path, device, inode)| {
            *path == self.path && *device == self.device && *inode == self.inode
        }) {
            live.swap_remove(position);
        }
    }
}

fn lock_failure(path: &Path) -> impl Fn(Errno) -> BankError + '_ {
    move |errno| BankError::io(FileAction::Lock, path)(io::Error::from(errno))
}

pub(crate) fn lock_shared_within(anchor: &LockAnchor, wait: Duration) -> Result<fs::File, BankError> {
    let _announced = anchor.announce_waiter()?;
    acquire(anchor, wait, fs::File::try_lock_shared)
}

pub(crate) fn hand_over(anchor: &LockAnchor) -> Result<(), BankError> {
    if anchor.writers_waiting()? {
        thread::sleep(HANDOVER_GAP);
    }
    Ok(())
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

#[cfg(test)]
mod tests;
