use std::fs::{self, TryLockError};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags, openat};

use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_owned, open_error, refused};
use crate::root::PinnedDir;

const GC_INTENT_FILE: &str = "gc.intent";
const GC_SWEEP_FILE: &str = "gc.sweep";
const LOCK_POLL: Duration = Duration::from_millis(5);
const SWEEP_YIELD: Duration = Duration::from_millis(1);
const HANDOVER_GAP: Duration = Duration::from_millis(10);

static LIVE_ANCHORS: Mutex<Vec<(PathBuf, u64, u64)>> = Mutex::new(Vec::new());

#[derive(Debug)]
pub(crate) struct LockAnchor {
    root: OwnedFd,
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl LockAnchor {
    pub(crate) fn pin(root: &PinnedDir) -> Result<Self, BankError> {
        let anchor = Self {
            root: root.duplicate()?,
            path: root.display_path().to_path_buf(),
            device: root.identity().0,
            inode: root.identity().1,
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
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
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
        ensure_owned(&self.path, opened.uid())?;
        let named_is_same =
            fs::symlink_metadata(&self.path).is_ok_and(|named| self.is(named.dev(), named.ino()));
        if self.is(opened.dev(), opened.ino()) && named_is_same {
            Ok(())
        } else {
            Err(refused(&self.path, Refusal::Replaced))
        }
    }

    pub(crate) fn ensure_current(&self) -> Result<(), BankError> {
        self.open().map(drop)
    }

    fn marker(&self, name: &str) -> Result<(PathBuf, fs::File), BankError> {
        let path = self.path.join(name);
        let descriptor = openat(
            &self.root,
            name,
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
        let (path, intent) = self.marker(GC_INTENT_FILE)?;
        intent
            .lock_shared()
            .map_err(BankError::io(FileAction::Lock, &path))?;
        Ok(intent)
    }

    fn sweep_announced(&self) -> Result<bool, BankError> {
        let (path, sweep) = self.marker(GC_SWEEP_FILE)?;
        match sweep.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(source)) => Err(BankError::Io {
                action: FileAction::Lock,
                path: path.into(),
                source,
            }),
        }
    }

    pub(crate) fn writers_waiting(&self) -> Result<bool, BankError> {
        let (path, intent) = self.marker(GC_INTENT_FILE)?;
        match intent.try_lock() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(source)) => Err(BankError::Io {
                action: FileAction::Lock,
                path: path.into(),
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

pub(crate) fn lock_shared_within(anchor: &LockAnchor, wait: Duration) -> Result<fs::File, BankError> {
    let _announced = anchor.announce_waiter()?;
    let file = anchor.open()?;
    let started = Instant::now();
    loop {
        let sweep_waiting = anchor.sweep_announced()?;
        if !sweep_waiting {
            match file.try_lock_shared() {
                Ok(()) => {
                    anchor.ensure_same(&file)?;
                    return Ok(file);
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(source)) => {
                    return Err(BankError::Io {
                        action: FileAction::Lock,
                        path: anchor.path.clone().into(),
                        source,
                    });
                }
            }
        }
        if started.elapsed() >= wait {
            return Err(BankError::Held { waited: wait });
        }
        thread::sleep(if sweep_waiting { SWEEP_YIELD } else { LOCK_POLL });
    }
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

pub(crate) struct Sweeping {
    _exclusive: fs::File,
    _announce: fs::File,
}

pub(crate) fn lock_sweep_within(anchor: &LockAnchor, wait: Duration) -> Result<Sweeping, BankError> {
    let started = Instant::now();
    let (path, announce) = anchor.marker(GC_SWEEP_FILE)?;
    wait_for(&path, &announce, wait, fs::File::try_lock)?;
    let exclusive = match lock_exclusive_within(anchor, wait.saturating_sub(started.elapsed())) {
        Ok(file) => file,
        Err(BankError::Held { .. }) => return Err(BankError::Held { waited: wait }),
        Err(error) => return Err(error),
    };
    Ok(Sweeping {
        _exclusive: exclusive,
        _announce: announce,
    })
}

fn acquire(
    anchor: &LockAnchor,
    wait: Duration,
    attempt: fn(&fs::File) -> Result<(), TryLockError>,
) -> Result<fs::File, BankError> {
    let file = anchor.open()?;
    wait_for(&anchor.path, &file, wait, attempt)?;
    anchor.ensure_same(&file)?;
    Ok(file)
}

fn wait_for(
    path: &Path,
    file: &fs::File,
    wait: Duration,
    attempt: fn(&fs::File) -> Result<(), TryLockError>,
) -> Result<(), BankError> {
    let started = Instant::now();
    loop {
        match attempt(file) {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if started.elapsed() < wait => thread::sleep(LOCK_POLL),
            Err(TryLockError::WouldBlock) => return Err(BankError::Held { waited: wait }),
            Err(TryLockError::Error(source)) => {
                return Err(BankError::Io {
                    action: FileAction::Lock,
                    path: path.to_path_buf().into(),
                    source,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
