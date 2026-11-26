use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::error::{BankError, FileAction, InvalidInput};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const NO_FOLLOW_OR_BLOCK: i32 = 0o400_000 | 0o4_000;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
const NO_FOLLOW_OR_BLOCK: i32 = 0;

pub(crate) fn read_regular_file(path: &Path, limit: u64) -> Result<Vec<u8>, BankError> {
    let listed = fs::symlink_metadata(path).map_err(BankError::io(FileAction::Read, path))?;
    if !listed.is_file() {
        return Err(not_regular(path));
    }
    let file = open_without_following(path)?;
    let opened = file.metadata().map_err(BankError::io(FileAction::Read, path))?;
    if !opened.is_file() {
        return Err(not_regular(path));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(BankError::io(FileAction::Read, path))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(InvalidInput::FileTooLarge {
            path: path.to_owned(),
            limit,
        }
        .into());
    }
    Ok(bytes)
}

fn open_without_following(path: &Path) -> Result<File, BankError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(NO_FOLLOW_OR_BLOCK)
        .open(path)
        .map_err(BankError::io(FileAction::Read, path))
}

fn not_regular(path: &Path) -> BankError {
    InvalidInput::NotARegularFile {
        path: path.to_owned(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_regular_file_is_read_whole_within_the_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("small.bin");
        fs::write(&path, b"abcd").unwrap();
        assert_eq!(read_regular_file(&path, 4).unwrap(), b"abcd");
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large.bin");
        fs::write(&path, b"abcde").unwrap();
        assert!(matches!(
            read_regular_file(&path, 4),
            Err(BankError::Input(InvalidInput::FileTooLarge { limit: 4, .. }))
        ));
    }

    #[test]
    fn opening_a_link_without_following_it_fails() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target.bin");
        fs::write(&target, b"abcd").unwrap();
        let link = directory.path().join("link.bin");
        symlink(&target, &link).unwrap();
        open_without_following(&link).unwrap_err();
        open_without_following(&target).unwrap();
    }

    #[test]
    fn a_folder_is_not_a_regular_file() {
        let directory = tempfile::tempdir().unwrap();
        assert!(matches!(
            read_regular_file(directory.path(), 4),
            Err(BankError::Input(InvalidInput::NotARegularFile { .. }))
        ));
    }

    #[test]
    fn a_missing_file_is_an_io_error_naming_the_read() {
        let directory = tempfile::tempdir().unwrap();
        assert!(matches!(
            read_regular_file(&directory.path().join("absent"), 4),
            Err(BankError::Io {
                action: FileAction::Read,
                ..
            })
        ));
    }
}
