use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, fstat, mkdirat, open, openat, renameat_with, statat,
    unlinkat,
};
use rustix::io::Errno;

use crate::bank::PRIVATE_DIR_MODE;
use crate::error::{BankError, FileAction, Refusal};
use crate::private_file::{ensure_free_space_on, ensure_owned, errno_error, refused};

const CHILD_CHUNK: usize = 1024;

pub(super) const STAGING_PREFIX: &str = ".imagebank-export-";
const ATTEMPTS: usize = 16;
const FILE_MODE: u32 = 0o600;
const PERMISSION_BITS: u32 = 0o777;
static NUMBER: AtomicU64 = AtomicU64::new(0);

pub(super) struct Staging {
    parent: OwnedFd,
    name: String,
    path: PathBuf,
    directory: OwnedFd,
    identity: (u64, u64),
    published: bool,
}

impl Staging {
    pub(super) fn create(parent_path: &Path) -> Result<Self, BankError> {
        fs::create_dir_all(parent_path).map_err(BankError::io(FileAction::CreateDir, parent_path))?;
        let parent = open(
            parent_path,
            OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::RDONLY,
            Mode::empty(),
        )
        .map_err(|errno| errno_error(parent_path, errno))?;
        for _ in 0..ATTEMPTS {
            let name = staging_name();
            match mkdirat(&parent, name.as_str(), Mode::from_raw_mode(PRIVATE_DIR_MODE)) {
                Ok(()) => return Self::open_created(parent, parent_path, name),
                Err(Errno::EXIST) => {}
                Err(errno) => {
                    return Err(BankError::io(FileAction::CreateDir, &parent_path.join(&name))(
                        io::Error::from(errno),
                    ));
                }
            }
        }
        Err(BankError::io(FileAction::CreateDir, parent_path)(
            io::Error::from(io::ErrorKind::AlreadyExists),
        ))
    }

    fn open_created(parent: OwnedFd, parent_path: &Path, name: String) -> Result<Self, BankError> {
        let path = parent_path.join(&name);
        let directory = openat(&parent, name.as_str(), directory_flags(), Mode::empty())
            .map_err(|errno| errno_error(&path, errno))?;
        let stat = fstat(&directory).map_err(|errno| errno_error(&path, errno))?;
        ensure_owned(&path, stat.st_uid)?;
        if stat.st_mode & PERMISSION_BITS != PRIVATE_DIR_MODE {
            return Err(refused(&path, Refusal::Replaced));
        }
        Ok(Self {
            parent,
            name,
            path,
            directory,
            identity: (stat.st_dev, stat.st_ino),
            published: false,
        })
    }

    #[cfg(test)]
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn reserve(&self, pending: usize) -> Result<(), BankError> {
        ensure_free_space_on(self.directory.as_fd(), &self.path, pending)
    }

    pub(super) fn write_new(&self, relative: &str, bytes: &[u8]) -> Result<(), BankError> {
        let (path, mut file) = self.open_new(relative)?;
        file.write_all(bytes)
            .map_err(BankError::io(FileAction::Write, &path))
    }

    pub(super) fn open_new(&self, relative: &str) -> Result<(PathBuf, File), BankError> {
        let mut folders: Vec<&str> = relative.split('/').collect();
        let file_name = folders.pop().unwrap_or_default();
        let mut chain: Vec<OwnedFd> = Vec::with_capacity(folders.len());
        let mut shown = self.path.clone();
        for folder in folders {
            shown.push(folder);
            let parent = chain.last().map_or(self.directory.as_fd(), |owned| owned.as_fd());
            let opened = open_folder(parent, folder, &shown)?;
            chain.push(opened);
        }
        let parent = chain.last().map_or(self.directory.as_fd(), |owned| owned.as_fd());
        let path = self.path.join(relative);
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let descriptor = openat(parent, file_name, flags, Mode::from_raw_mode(FILE_MODE))
            .map_err(|errno| write_error(&path, errno))?;
        Ok((path, File::from(descriptor)))
    }

    pub(super) fn clear_empty_target(&self, target: &Path, target_name: &OsStr) -> Result<(), BankError> {
        match unlinkat(&self.parent, target_name, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(errno) => Err(write_error(target, errno)),
        }
    }

    pub(super) fn publish(mut self, target: &Path, target_name: &OsStr) -> Result<(), BankError> {
        self.ensure_still_named()?;
        renameat_with(
            &self.parent,
            self.name.as_str(),
            &self.parent,
            target_name,
            RenameFlags::NOREPLACE,
        )
        .map_err(|errno| publish_error(target, errno))?;
        self.published = true;
        Ok(())
    }

    fn ensure_still_named(&self) -> Result<(), BankError> {
        match statat(&self.parent, self.name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(listed) if FileType::from_raw_mode(listed.st_mode) == FileType::Symlink => {
                Err(refused(&self.path, Refusal::Link))
            }
            Ok(listed) if (listed.st_dev, listed.st_ino) == self.identity => Ok(()),
            Ok(_) | Err(Errno::NOENT) => Err(refused(&self.path, Refusal::Replaced)),
            Err(errno) => Err(errno_error(&self.path, errno)),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        empty_directory(self.directory.as_fd()).unwrap_or(());
        if self.ensure_still_named().is_ok() {
            unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR).unwrap_or(());
        }
    }
}

fn staging_name() -> String {
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    format!("{STAGING_PREFIX}{}-{number}", process::id())
}

fn directory_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY
}

fn open_folder(parent: BorrowedFd<'_>, name: &str, path: &Path) -> Result<OwnedFd, BankError> {
    match mkdirat(parent, name, Mode::from_raw_mode(PRIVATE_DIR_MODE)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(errno) => return Err(BankError::io(FileAction::CreateDir, path)(io::Error::from(errno))),
    }
    let folder =
        openat(parent, name, directory_flags(), Mode::empty()).map_err(|errno| errno_error(path, errno))?;
    let stat = fstat(folder.as_fd()).map_err(|errno| errno_error(path, errno))?;
    ensure_owned(path, stat.st_uid)?;
    Ok(folder)
}

fn publish_error(target: &Path, errno: Errno) -> BankError {
    match errno {
        Errno::INVAL => BankError::io(FileAction::Write, target)(io::Error::from(io::ErrorKind::Unsupported)),
        other => write_error(target, other),
    }
}

fn write_error(path: &Path, errno: Errno) -> BankError {
    if errno == Errno::LOOP {
        refused(path, Refusal::Link)
    } else {
        BankError::io(FileAction::Write, path)(io::Error::from(errno))
    }
}

fn empty_directory(directory: BorrowedFd<'_>) -> io::Result<()> {
    let mut entries = Dir::read_from(directory)?;
    loop {
        let names = next_names(&mut entries)?;
        if names.is_empty() {
            return Ok(());
        }
        for name in names {
            let listed = statat(directory, name.as_c_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(listed.st_mode) == FileType::Directory {
                let child = openat(directory, name.as_c_str(), directory_flags(), Mode::empty())?;
                empty_directory(child.as_fd())?;
                unlinkat(directory, name.as_c_str(), AtFlags::REMOVEDIR)?;
            } else {
                unlinkat(directory, name.as_c_str(), AtFlags::empty())?;
            }
        }
    }
}

fn next_names(entries: &mut Dir) -> io::Result<Vec<CString>> {
    let mut names = Vec::with_capacity(CHILD_CHUNK);
    while names.len() < CHILD_CHUNK {
        let Some(entry) = entries.next() else {
            break;
        };
        let entry = entry?;
        let name = entry.file_name();
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::Staging;
    use crate::error::BankError;

    #[test]
    fn a_staging_folder_holding_more_entries_than_one_chunk_is_emptied_on_drop() {
        let parent = tempfile::tempdir().unwrap();
        let path = {
            let staging = Staging::create(parent.path()).unwrap();
            for index in 0..(2 * 1024 + 3) {
                staging.write_new(&format!("sources/{index}.bin"), b"x").unwrap();
            }
            staging.path().to_path_buf()
        };
        assert!(!path.exists());
    }

    #[test]
    fn a_new_staged_file_is_owner_only() {
        let parent = tempfile::tempdir().unwrap();
        let staging = Staging::create(parent.path()).unwrap();
        staging.write_new("sources/exported.png", b"bytes").unwrap();
        let path = staging.path().join("sources/exported.png");
        assert_eq!(fs::read(&path).unwrap(), b"bytes");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn an_existing_staged_file_is_never_overwritten() {
        let parent = tempfile::tempdir().unwrap();
        let staging = Staging::create(parent.path()).unwrap();
        staging.write_new("exported.png", b"kept").unwrap();
        assert!(matches!(
            staging.write_new("exported.png", b"replaced"),
            Err(BankError::Io { .. })
        ));
        assert_eq!(fs::read(staging.path().join("exported.png")).unwrap(), b"kept");
    }

    #[test]
    fn a_link_where_a_staged_file_goes_is_not_written_through() {
        let parent = tempfile::tempdir().unwrap();
        let outside = parent.path().join("outside.png");
        fs::write(&outside, b"kept").unwrap();
        let staging = Staging::create(parent.path()).unwrap();
        symlink(&outside, staging.path().join("exported.png")).unwrap();
        assert!(staging.write_new("exported.png", b"replaced").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"kept");
    }
}
