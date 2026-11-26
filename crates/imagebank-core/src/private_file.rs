use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::statvfs;
use rustix::io::Errno;
use rustix::process::geteuid;

use crate::error::{BankError, FileAction, Refusal};

const PRIVATE_MODE: u32 = 0o600;
pub(crate) const FREE_SPACE_RESERVE: u64 = 512 * 1024 * 1024;
const PERMISSION_BITS: u32 = 0o777;
const SIDECAR_SUFFIXES: [&str; 2] = ["-wal", "-shm"];

pub(crate) fn ensure_free_space(path: &Path, pending: usize) -> Result<(), BankError> {
    let stat =
        statvfs(path).map_err(|errno| BankError::io(FileAction::Write, path)(io::Error::from(errno)))?;
    let pending = u64::try_from(pending).unwrap_or(u64::MAX);
    check_reserve(path, stat.f_bavail.saturating_mul(stat.f_frsize), pending)
}

fn check_reserve(path: &Path, available: u64, pending: u64) -> Result<(), BankError> {
    if available < FREE_SPACE_RESERVE.saturating_add(pending) {
        return Err(BankError::io(FileAction::Write, path)(io::Error::from(
            io::ErrorKind::StorageFull,
        )));
    }
    Ok(())
}

pub(crate) fn create_private_new(path: &Path, bytes: &[u8]) -> Result<(), BankError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_MODE)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(BankError::io(FileAction::Write, path))?;
    file.write_all(bytes)
        .map_err(BankError::io(FileAction::Write, path))
}

pub(crate) fn open_private(path: &Path, action: FileAction) -> Result<File, BankError> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(PRIVATE_MODE)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|source| open_error(path, action, source))?;
    let metadata = file.metadata().map_err(BankError::io(action, path))?;
    ensure_owned(path, metadata.uid())?;
    let mode = metadata.permissions().mode() & PERMISSION_BITS;
    if mode & !PRIVATE_MODE != 0 {
        file.set_permissions(Permissions::from_mode(PRIVATE_MODE))
            .map_err(BankError::io(action, path))?;
    }
    Ok(file)
}

pub(crate) fn ensure_owned(path: &Path, owner: u32) -> Result<(), BankError> {
    if owner == geteuid().as_raw() {
        Ok(())
    } else {
        Err(refused(path, Refusal::NotOwned))
    }
}

pub(crate) fn open_no_follow(path: &Path, action: FileAction) -> Result<File, BankError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|source| open_error(path, action, source))?;
    let metadata = file.metadata().map_err(BankError::io(action, path))?;
    ensure_owned(path, metadata.uid())?;
    Ok(file)
}

pub(crate) fn open_error(path: &Path, action: FileAction, source: io::Error) -> BankError {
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use std::io;
    use std::path::Path;

    use rustix::process::geteuid;

    use super::{FREE_SPACE_RESERVE, check_reserve, create_private_new, ensure_owned};
    use crate::error::BankError;
    use crate::error::Refusal;

    #[test]
    fn a_file_owned_by_another_user_is_refused() {
        let foreign = geteuid().as_raw().wrapping_add(1);
        assert!(matches!(
            ensure_owned(Path::new("bank"), foreign),
            Err(BankError::Refused {
                refusal: Refusal::NotOwned,
                ..
            })
        ));
    }

    #[test]
    fn a_disk_below_the_reserve_is_refused_as_storage_full() {
        assert!(matches!(
            check_reserve(Path::new("bank"), FREE_SPACE_RESERVE - 1, 0),
            Err(BankError::Io { source, .. }) if source.kind() == io::ErrorKind::StorageFull
        ));
    }

    #[test]
    fn a_disk_at_the_reserve_is_accepted() {
        check_reserve(Path::new("bank"), FREE_SPACE_RESERVE, 0).unwrap();
    }

    #[test]
    fn a_write_that_would_cross_the_reserve_is_refused() {
        assert!(matches!(
            check_reserve(Path::new("bank"), FREE_SPACE_RESERVE + 10, 11),
            Err(BankError::Io { source, .. }) if source.kind() == io::ErrorKind::StorageFull
        ));
    }

    #[test]
    fn a_write_that_ends_exactly_at_the_reserve_is_accepted() {
        check_reserve(Path::new("bank"), FREE_SPACE_RESERVE + 10, 10).unwrap();
    }

    #[test]
    fn a_new_private_file_is_owner_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("exported.png");
        create_private_new(&path, b"bytes").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"bytes");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("exported.png");
        fs::write(&path, b"kept").unwrap();
        assert!(matches!(
            create_private_new(&path, b"replaced"),
            Err(BankError::Io { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), b"kept");
    }

    #[test]
    fn a_link_at_the_path_is_not_written_through() {
        let directory = tempfile::tempdir().unwrap();
        let outside = directory.path().join("outside.png");
        fs::write(&outside, b"kept").unwrap();
        let path = directory.path().join("exported.png");
        symlink(&outside, &path).unwrap();
        assert!(create_private_new(&path, b"replaced").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"kept");
    }
}
