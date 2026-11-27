use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, fstat, fsync, mkdirat, openat, renameat, statat, unlinkat,
};
use rustix::io::Errno;

use super::TEMP_PREFIX;
use crate::bank::PRIVATE_DIR_MODE;
use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_owned, errno_error, refused};
use crate::root::refuse_link_named;

static TEMP_NUMBER: AtomicU64 = AtomicU64::new(0);
const TEMP_ATTEMPTS: usize = 16;
const TEMP_MODE: u32 = 0o600;

struct Pending<'a> {
    shard: BorrowedFd<'a>,
    name: Option<String>,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(name) = &self.name {
            unlinkat(self.shard, name.as_str(), AtFlags::empty()).unwrap_or(());
        }
    }
}

fn directory_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY
}

fn ensure_owned_directory(path: &Path, descriptor: BorrowedFd<'_>) -> Result<(), BankError> {
    let stat = fstat(descriptor).map_err(|errno| errno_error(path, errno))?;
    ensure_owned(path, stat.st_uid)
}

pub(super) fn open_shard_for_write(
    root: BorrowedFd<'_>,
    root_path: &Path,
    name: &str,
) -> Result<(OwnedFd, bool), BankError> {
    let path = root_path.join(name);
    refuse_link_named(&root, name, &path)?;
    let created = match mkdirat(root, name, Mode::from_raw_mode(PRIVATE_DIR_MODE)) {
        Ok(()) => true,
        Err(Errno::EXIST) => false,
        Err(errno) => {
            return Err(BankError::io(FileAction::CreateDir, &path)(io::Error::from(
                errno,
            )));
        }
    };
    let descriptor =
        openat(root, name, directory_flags(), Mode::empty()).map_err(|errno| errno_error(&path, errno))?;
    ensure_owned_directory(&path, descriptor.as_fd())?;
    Ok((descriptor, created))
}

pub(super) fn open_shard_for_read(
    root: BorrowedFd<'_>,
    root_path: &Path,
    name: &str,
) -> Result<OwnedFd, BankError> {
    let path = root_path.join(name);
    let descriptor =
        openat(root, name, directory_flags(), Mode::empty()).map_err(|errno| errno_error(&path, errno))?;
    ensure_owned_directory(&path, descriptor.as_fd())?;
    Ok(descriptor)
}

pub(super) fn remove_stored(
    root: BorrowedFd<'_>,
    root_path: &Path,
    shard_name: &str,
    file_name: &str,
) -> Result<(), BankError> {
    let shard_path = root_path.join(shard_name);
    let shard = match openat(root, shard_name, directory_flags(), Mode::empty()) {
        Ok(shard) => shard,
        Err(Errno::NOENT) => return Ok(()),
        Err(errno) => return Err(errno_error(&shard_path, errno)),
    };
    ensure_owned_directory(&shard_path, shard.as_fd())?;
    match unlinkat(shard.as_fd(), file_name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(errno) => Err(errno_error(&shard_path.join(file_name), errno)),
    }
}

pub(super) struct OpenedFile {
    pub(super) file: File,
    pub(super) metadata: Metadata,
}

pub(super) fn open_file(shard: BorrowedFd<'_>, name: &str, path: &Path) -> Result<OpenedFile, BankError> {
    let descriptor = openat(
        shard,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|errno| errno_error(path, errno))?;
    let file = File::from(descriptor);
    let metadata = file.metadata().map_err(BankError::io(FileAction::Read, path))?;
    ensure_owned(path, metadata.uid())?;
    Ok(OpenedFile { file, metadata })
}

pub(super) fn sync(descriptor: BorrowedFd<'_>, path: &Path) -> Result<(), BankError> {
    fsync(descriptor).map_err(|errno| BankError::io(FileAction::Write, path)(io::Error::from(errno)))
}

pub(super) fn store(
    root: BorrowedFd<'_>,
    shard: BorrowedFd<'_>,
    shard_name: &str,
    file_name: &str,
    bytes: &[u8],
    shard_path: &Path,
) -> Result<(), BankError> {
    let (temp_name, mut temp) = create_temp(shard, shard_path)?;
    let mut pending = Pending {
        shard,
        name: Some(temp_name.clone()),
    };
    let temp_path = shard_path.join(&temp_name);
    temp.write_all(bytes)
        .and_then(|()| temp.sync_all())
        .map_err(BankError::io(FileAction::Write, &temp_path))?;
    ensure_still_named(root, shard_name, shard, shard_path)?;
    renameat(shard, temp_name.as_str(), shard, file_name).map_err(|errno| {
        BankError::io(FileAction::Write, &shard_path.join(file_name))(io::Error::from(errno))
    })?;
    pending.name = None;
    Ok(())
}

fn create_temp(shard: BorrowedFd<'_>, shard_path: &Path) -> Result<(String, File), BankError> {
    for _ in 0..TEMP_ATTEMPTS {
        let number = TEMP_NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{TEMP_PREFIX}{}-{number}", process::id());
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        match openat(shard, name.as_str(), flags, Mode::from_raw_mode(TEMP_MODE)) {
            Ok(descriptor) => return Ok((name, File::from(descriptor))),
            Err(Errno::EXIST) => {}
            Err(errno) => return Err(errno_error(&shard_path.join(&name), errno)),
        }
    }
    Err(BankError::io(FileAction::Write, shard_path)(io::Error::from(
        io::ErrorKind::AlreadyExists,
    )))
}

fn ensure_still_named(
    root: BorrowedFd<'_>,
    name: &str,
    shard: BorrowedFd<'_>,
    shard_path: &Path,
) -> Result<(), BankError> {
    let held = fstat(shard).map_err(|errno| errno_error(shard_path, errno))?;
    match statat(root, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) if FileType::from_raw_mode(listed.st_mode) == FileType::Symlink => {
            Err(refused(shard_path, Refusal::Link))
        }
        Ok(listed) if listed.st_dev == held.st_dev && listed.st_ino == held.st_ino => Ok(()),
        Ok(_) | Err(Errno::NOENT) => Err(refused(shard_path, Refusal::Replaced)),
        Err(errno) => Err(errno_error(shard_path, errno)),
    }
}
