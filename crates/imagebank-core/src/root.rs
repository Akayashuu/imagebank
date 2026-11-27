use std::env::current_dir;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, FileType, FsWord, Mode, OFlags, fstat, fstatfs, mkdirat, open, openat, statat};
use rustix::io::Errno;
use rustix::path::Arg;

use crate::bank::PRIVATE_DIR_MODE;
use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_owned, errno_error, refused};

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
        let descriptor = walk_from_root(display)?;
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
        let filesystem = fstatfs(&descriptor).map_err(|errno| errno_error(display, errno))?;
        if is_network_filesystem(filesystem.f_type) {
            return Err(refused(display, Refusal::NetworkFilesystem));
        }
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

fn walk_from_root(display: &Path) -> Result<OwnedFd, BankError> {
    let absolute = current_dir()
        .map_err(BankError::io(FileAction::Read, display))?
        .join(display);
    let mut current = open(Path::new("/"), directory_flags(), Mode::empty())
        .map_err(|errno| errno_error(display, errno))?;
    for component in absolute.components() {
        match component {
            Component::Normal(name) => current = descend(&current, name, display)?,
            Component::ParentDir => current = descend(&current, OsStr::new(".."), display)?,
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    Ok(current)
}

fn descend(parent: &OwnedFd, name: &OsStr, display: &Path) -> Result<OwnedFd, BankError> {
    refuse_link_named(parent, name, display)?;
    match openat(parent, name, directory_flags(), Mode::empty()) {
        Ok(child) => Ok(child),
        Err(Errno::NOENT) => {
            match mkdirat(parent, name, Mode::from_raw_mode(PRIVATE_DIR_MODE)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(errno) => {
                    return Err(BankError::io(FileAction::CreateDir, display)(io::Error::from(
                        errno,
                    )));
                }
            }
            openat(parent, name, directory_flags(), Mode::empty())
                .map_err(|errno| errno_error(display, errno))
        }
        Err(errno) => Err(errno_error(display, errno)),
    }
}

pub(crate) fn refuse_link_named(parent: &impl AsFd, name: impl Arg, display: &Path) -> Result<(), BankError> {
    match statat(parent.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) if FileType::from_raw_mode(listed.st_mode) == FileType::Symlink => {
            Err(refused(display, Refusal::Link))
        }
        Ok(_) | Err(Errno::NOENT) => Ok(()),
        Err(errno) => Err(errno_error(display, errno)),
    }
}

const NETWORK_FILESYSTEMS: [u64; 15] = [
    0x6969,
    0xFF53_4D42,
    0x517B,
    0xFE53_4D42,
    0x7375_7245,
    0x5346_414F,
    0x6B41_4653,
    0x0102_1997,
    0x00C3_6400,
    0x0BD0_0BD0,
    0x4750_4653,
    0x564C,
    0x0116_1970,
    0x7461_636F,
    0x6573_5546,
];

fn is_network_filesystem(magic: FsWord) -> bool {
    NETWORK_FILESYSTEMS
        .iter()
        .any(|&known| FsWord::try_from(known).is_ok_and(|known| known == magic))
}

fn directory_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use rustix::fs::FsWord;

    use super::{PinnedDir, is_network_filesystem};
    use crate::error::{BankError, Refusal};

    fn magic(value: u64) -> FsWord {
        FsWord::try_from(value).unwrap()
    }

    #[test]
    fn the_network_filesystems_are_classified_as_network() {
        for value in [
            0x6969,
            0xFF53_4D42,
            0x517B,
            0xFE53_4D42,
            0x7375_7245,
            0x5346_414F,
            0x6B41_4653,
            0x0102_1997,
            0x00C3_6400,
            0x0BD0_0BD0,
            0x4750_4653,
            0x564C,
            0x0116_1970,
            0x7461_636F,
            0x6573_5546,
        ] {
            assert!(is_network_filesystem(magic(value)), "{value:#x}");
        }
    }

    #[test]
    fn the_local_filesystems_are_not_classified_as_network() {
        for value in [0xEF53, 0x0102_1994, 0x9123_683E, 0x5846_5342, 0x2FC1_2FC1] {
            assert!(!is_network_filesystem(magic(value)), "{value:#x}");
        }
    }

    #[test]
    fn a_link_in_a_parent_component_of_the_root_is_refused_and_nothing_is_created_behind_it() {
        let directory = tempfile::tempdir().unwrap();
        let real = directory.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = directory.path().join("link");
        symlink(&real, &link).unwrap();
        let outcome = PinnedDir::open_root(&link.join("bank"));
        assert!(matches!(
            outcome,
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ));
        assert!(!real.join("bank").exists());
    }
}
