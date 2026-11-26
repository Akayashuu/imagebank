use std::fs::DirBuilder;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, mkdirat, open, openat, statat};
use rustix::io::Errno;

use crate::bank::PRIVATE_DIR_MODE;
use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_owned, errno_error, refuse_link_if_present, refused};

#[derive(Debug)]
pub(crate) struct PinnedDir {
    descriptor: OwnedFd,
    pinned: PathBuf,
    display: PathBuf,
    device: u64,
    inode: u64,
}

impl PinnedDir {
    pub(crate) fn open_root(display: &Path) -> Result<Self, BankError> {
        refuse_link_if_present(display)?;
        DirBuilder::new()
            .recursive(true)
            .mode(PRIVATE_DIR_MODE)
            .create(display)
            .map_err(BankError::io(FileAction::CreateDir, display))?;
        let descriptor =
            open(display, directory_flags(), Mode::empty()).map_err(|errno| errno_error(display, errno))?;
        Self::from_descriptor(descriptor, display)
    }

    pub(crate) fn open_child(&self, name: &str) -> Result<Self, BankError> {
        let display = self.display.join(name);
        refuse_link_named(&self.descriptor, name, &display)?;
        match mkdirat(&self.descriptor, name, Mode::from_raw_mode(PRIVATE_DIR_MODE)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(errno) => {
                return Err(BankError::io(FileAction::CreateDir, &display)(io::Error::from(
                    errno,
                )));
            }
        }
        let descriptor = openat(&self.descriptor, name, directory_flags(), Mode::empty())
            .map_err(|errno| errno_error(&display, errno))?;
        Self::from_descriptor(descriptor, &display)
    }

    fn from_descriptor(descriptor: OwnedFd, display: &Path) -> Result<Self, BankError> {
        let stat = fstat(&descriptor).map_err(|errno| errno_error(display, errno))?;
        ensure_owned(display, stat.st_uid)?;
        let pinned = PathBuf::from(format!("/proc/self/fd/{}", descriptor.as_raw_fd()));
        Ok(Self {
            descriptor,
            pinned,
            display: display.to_path_buf(),
            device: stat.st_dev,
            inode: stat.st_ino,
        })
    }

    pub(crate) fn descriptor(&self) -> BorrowedFd<'_> {
        self.descriptor.as_fd()
    }

    pub(crate) fn duplicate(&self) -> Result<OwnedFd, BankError> {
        self.descriptor
            .try_clone()
            .map_err(BankError::io(FileAction::Lock, &self.display))
    }

    pub(crate) fn pinned_path(&self) -> &Path {
        &self.pinned
    }

    pub(crate) fn display_path(&self) -> &Path {
        &self.display
    }

    pub(crate) fn identity(&self) -> (u64, u64) {
        (self.device, self.inode)
    }
}

pub(crate) fn refuse_link_named(parent: &impl AsFd, name: &str, display: &Path) -> Result<(), BankError> {
    match statat(parent.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) if FileType::from_raw_mode(listed.st_mode) == FileType::Symlink => {
            Err(refused(display, Refusal::Link))
        }
        Ok(_) | Err(Errno::NOENT) => Ok(()),
        Err(errno) => Err(errno_error(display, errno)),
    }
}

fn directory_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY
}
