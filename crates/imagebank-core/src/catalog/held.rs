use std::fs::{self, Metadata};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat, fchmod, fstat, openat, statat};
use rustix::io::Errno;

use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{SIDECAR_SUFFIXES, ensure_owned, refused};
use crate::root::PinnedDir;

const PRIVATE_MODE: u32 = 0o600;
const PERMISSION_BITS: u32 = 0o777;

#[derive(Debug)]
pub(super) struct HeldDatabase {
    path: PathBuf,
    name: String,
    directory: OwnedFd,
    database: OwnedFd,
}

impl HeldDatabase {
    pub(super) fn open(root: &PinnedDir, name: &str) -> Result<Self, BankError> {
        let path = root.display_path().join(name);
        let database = openat(
            root.descriptor(),
            name,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(PRIVATE_MODE),
        )
        .map_err(|errno| write_error(&path, errno))?;
        let held = Self {
            path,
            name: name.to_owned(),
            directory: root.duplicate()?,
            database,
        };
        held.make_private()?;
        Ok(held)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn check(&self) -> Result<(), BankError> {
        self.check_name_still_held()?;
        self.check_sidecars()
    }

    fn make_private(&self) -> Result<(), BankError> {
        let stat = fstat(&self.database).map_err(|errno| write_error(&self.path, errno))?;
        if !is_regular_mode(stat.st_mode) {
            return Err(refused(&self.path, Refusal::NotRegular));
        }
        ensure_owned(&self.path, stat.st_uid)?;
        if stat.st_mode & PERMISSION_BITS & !PRIVATE_MODE != 0 {
            fchmod(&self.database, Mode::from_raw_mode(PRIVATE_MODE))
                .map_err(|errno| write_error(&self.path, errno))?;
        }
        Ok(())
    }

    fn check_name_still_held(&self) -> Result<(), BankError> {
        let held = fstat(&self.database).map_err(|errno| write_error(&self.path, errno))?;
        match listed(&self.path)? {
            Some(metadata) if metadata.file_type().is_symlink() => Err(refused(&self.path, Refusal::Link)),
            Some(metadata)
                if metadata.is_file() && (metadata.dev(), metadata.ino()) == (held.st_dev, held.st_ino) =>
            {
                Ok(())
            }
            _ => Err(refused(&self.path, Refusal::Replaced)),
        }
    }

    fn check_sidecars(&self) -> Result<(), BankError> {
        for suffix in SIDECAR_SUFFIXES {
            let sidecar = format!("{}{suffix}", self.name);
            let path = sidecar_of(&self.path, suffix);
            match statat(&self.directory, sidecar.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if is_unlinked(&stat) => {}
                Ok(stat) => ensure_private_sidecar(&path, &stat)?,
                Err(Errno::NOENT) => {}
                Err(errno) => return Err(write_error(&path, errno)),
            }
        }
        Ok(())
    }
}

fn is_unlinked(stat: &Stat) -> bool {
    stat.st_nlink == 0
}

fn ensure_private_sidecar(path: &Path, stat: &Stat) -> Result<(), BankError> {
    if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
        return Err(refused(path, Refusal::Link));
    }
    if !is_regular_mode(stat.st_mode) {
        return Err(refused(path, Refusal::NotRegular));
    }
    ensure_owned(path, stat.st_uid)?;
    if stat.st_nlink != 1 {
        return Err(refused(path, Refusal::Linked));
    }
    if stat.st_mode & PERMISSION_BITS != PRIVATE_MODE {
        return Err(refused(path, Refusal::NotPrivate));
    }
    Ok(())
}

fn listed(path: &Path) -> Result<Option<Metadata>, BankError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(BankError::io(FileAction::Read, path)(error)),
    }
}

fn sidecar_of(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn is_regular_mode(mode: u32) -> bool {
    mode & libc::S_IFMT == libc::S_IFREG
}

fn write_error(path: &Path, errno: Errno) -> BankError {
    if errno == Errno::LOOP {
        refused(path, Refusal::Link)
    } else {
        BankError::io(FileAction::Write, path)(io::Error::from(errno))
    }
}
