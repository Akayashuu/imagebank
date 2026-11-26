use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::io::Errno;

use crate::error::{BankError, FileAction, Refusal};

const PRIVATE_MODE: u32 = 0o600;
const PERMISSION_BITS: u32 = 0o777;
const SIDECAR_SUFFIXES: [&str; 2] = ["-wal", "-shm"];

pub(crate) fn open_private(path: &Path, action: FileAction) -> Result<File, BankError> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(PRIVATE_MODE)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|source| open_error(path, action, source))?;
    let mode = file
        .metadata()
        .map_err(BankError::io(action, path))?
        .permissions()
        .mode()
        & PERMISSION_BITS;
    if mode & !PRIVATE_MODE != 0 {
        file.set_permissions(Permissions::from_mode(PRIVATE_MODE))
            .map_err(BankError::io(action, path))?;
    }
    Ok(file)
}

pub(crate) fn open_no_follow(path: &Path, action: FileAction) -> Result<File, BankError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|source| open_error(path, action, source))
}

fn open_error(path: &Path, action: FileAction, source: io::Error) -> BankError {
    if source.raw_os_error() == Some(libc::ELOOP) {
        refused(path, Refusal::Link)
    } else {
        BankError::io(action, path)(source)
    }
}

pub(crate) fn refuse_link_if_present(path: &Path) -> Result<(), BankError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(refused(path, Refusal::Link)),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(BankError::io(FileAction::Read, path)(error)),
    }
}

pub(crate) fn sidecars_of(database: &Path) -> Vec<PathBuf> {
    SIDECAR_SUFFIXES
        .iter()
        .map(|suffix| {
            let mut name = database.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect()
}

pub(crate) fn errno_error(path: &Path, errno: Errno) -> BankError {
    if errno == Errno::LOOP {
        refused(path, Refusal::Link)
    } else if errno == Errno::NOTDIR {
        refused(path, Refusal::NotADirectory)
    } else {
        BankError::io(FileAction::Read, path)(io::Error::from(errno))
    }
}

pub(crate) fn refused(path: &Path, refusal: Refusal) -> BankError {
    BankError::Refused {
        path: path.to_owned(),
        refusal,
    }
}
