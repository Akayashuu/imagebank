use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, RawMode, open, openat, statat};
use rustix::io::Errno;

use crate::error::{BankError, FileAction, InvalidInput, Refusal};
use crate::image::MAX_IMAGE_BYTES;
use crate::private_file::{errno_error, refused};

const FOLDER_FLAGS: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::RDONLY)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::RDONLY)
    .union(OFlags::CLOEXEC);

pub(crate) fn read_regular_file(path: &Path, limit: u64) -> Result<Vec<u8>, BankError> {
    let listed = fs::symlink_metadata(path).map_err(BankError::io(FileAction::Read, path))?;
    if !listed.is_file() {
        return Err(not_regular(path));
    }
    let file = open_without_following(path)?;
    read_capped(file, path, limit)
}

/// A folder opened once and kept open, so later reads walk from the same folder.
#[derive(Debug)]
pub struct HeldRoot {
    descriptor: OwnedFd,
    path: PathBuf,
}

impl HeldRoot {
    /// Opens the folder and keeps its descriptor.
    ///
    /// # Errors
    ///
    /// Returns [`BankError`] when the folder cannot be opened as a directory.
    pub fn open(root: &Path) -> Result<Self, BankError> {
        let descriptor = open(
            root,
            OFlags::DIRECTORY.union(OFlags::RDONLY).union(OFlags::CLOEXEC),
            Mode::empty(),
        )
        .map_err(|errno| errno_error(root, errno))?;
        Ok(Self {
            descriptor,
            path: root.to_owned(),
        })
    }

    /// The folder as it was opened.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads an image under this folder without following links on the way.
    ///
    /// # Errors
    ///
    /// Returns [`BankError::Refused`] when a component is a link, and other [`BankError`]
    /// variants when the file cannot be read or is over the image limit.
    pub fn read_image(&self, relative: &Path) -> Result<Vec<u8>, BankError> {
        self.read(relative, u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX))
    }

    pub(crate) fn read(&self, relative: &Path, limit: u64) -> Result<Vec<u8>, BankError> {
        let path = self.path.join(relative);
        let file = self.open_file(relative, &path)?;
        read_capped(file, &path, limit)
    }

    pub(crate) fn folder_at(&self, relative: &Path) -> Result<OwnedFd, BankError> {
        let path = self.path.join(relative);
        self.open_folder(relative, &path)
    }

    pub(crate) fn list_folder(&self, folder: &OwnedFd, relative: &Path) -> Result<Vec<Entry>, BankError> {
        let path = self.path.join(relative);
        let mut listing = Dir::read_from(folder).map_err(|errno| errno_error(&path, errno))?;
        let mut entries = Vec::new();
        for item in &mut listing {
            let item = item.map_err(|errno| errno_error(&path, errno))?;
            let name = item.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let kind = match statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => kind_of(stat.st_mode),
                Err(Errno::NOENT) => continue,
                Err(errno) => return Err(errno_error(&path, errno)),
            };
            entries.push(Entry {
                name: OsStr::from_bytes(name.to_bytes()).to_owned(),
                kind,
            });
        }
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(entries)
    }

    pub(crate) fn open_child_folder(
        &self,
        folder: &OwnedFd,
        name: &OsStr,
        relative: &Path,
    ) -> Result<OwnedFd, BankError> {
        let path = self.path.join(relative);
        refuse_link(folder, name, &path)?;
        openat(folder, name, FOLDER_FLAGS, Mode::empty()).map_err(|errno| errno_error(&path, errno))
    }

    pub(crate) fn kind(&self, relative: &Path) -> Result<Option<Kind>, BankError> {
        let path = self.path.join(relative);
        let Some(name) = relative.file_name() else {
            return Ok(None);
        };
        let parent = self.open_folder(relative.parent().unwrap_or(Path::new("")), &path)?;
        match statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(kind_of(stat.st_mode))),
            Err(Errno::NOENT) => Ok(None),
            Err(errno) => Err(errno_error(&path, errno)),
        }
    }

    fn open_folder(&self, relative: &Path, path: &Path) -> Result<OwnedFd, BankError> {
        let names = components_of(relative, path)?;
        self.open_names(&names, path)
    }

    fn open_names(&self, names: &[&OsStr], path: &Path) -> Result<OwnedFd, BankError> {
        let mut current = self
            .descriptor
            .try_clone()
            .map_err(BankError::io(FileAction::Read, path))?;
        for &name in names {
            refuse_link(&current, name, path)?;
            current = openat(&current, name, FOLDER_FLAGS, Mode::empty())
                .map_err(|errno| errno_error(path, errno))?;
        }
        Ok(current)
    }

    fn open_file(&self, relative: &Path, path: &Path) -> Result<File, BankError> {
        let names = components_of(relative, path)?;
        let Some((&file_name, folders)) = names.split_last() else {
            return Err(not_regular(path));
        };
        let parent = self.open_names(folders, path)?;
        refuse_link(&parent, file_name, path)?;
        let file = openat(&parent, file_name, FILE_FLAGS, Mode::empty())
            .map_err(|errno| errno_error(path, errno))?;
        Ok(File::from(file))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) kind: Kind,
}

fn kind_of(mode: RawMode) -> Kind {
    let file_type = FileType::from_raw_mode(mode);
    if file_type == FileType::Symlink {
        Kind::Link
    } else if file_type == FileType::Directory {
        Kind::Folder
    } else if file_type == FileType::RegularFile {
        Kind::File
    } else {
        Kind::Other
    }
}

fn components_of<'a>(relative: &'a Path, path: &Path) -> Result<Vec<&'a OsStr>, BankError> {
    relative
        .components()
        .map(|component| match component {
            Component::Normal(name) => Ok(name),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
                Err(outside_root(path))
            }
        })
        .collect()
}

fn read_capped(file: File, path: &Path, limit: u64) -> Result<Vec<u8>, BankError> {
    let opened = file.metadata().map_err(BankError::io(FileAction::Read, path))?;
    if !opened.is_file() {
        return Err(not_regular(path));
    }
    let bytes = read_at_most(file, opened.len(), limit).map_err(BankError::io(FileAction::Read, path))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(InvalidInput::FileTooLarge {
            path: path.to_owned().into(),
            limit,
        }
        .into());
    }
    Ok(bytes)
}

/// Reads at most `limit + 1` bytes, reserving from `stated_length` and keeping no more than one spare byte.
///
/// # Errors
///
/// Returns the reader's error.
pub fn read_at_most(reader: impl Read, stated_length: u64, limit: u64) -> io::Result<Vec<u8>> {
    let reserved = usize::try_from(stated_length.min(limit).saturating_add(1)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(reserved);
    reader.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.capacity() > bytes.len().saturating_add(1) {
        bytes.shrink_to_fit();
    }
    Ok(bytes)
}

fn open_without_following(path: &Path) -> Result<File, BankError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(BankError::io(FileAction::Read, path))
}

fn refuse_link(directory: &OwnedFd, name: &OsStr, path: &Path) -> Result<(), BankError> {
    match statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) if FileType::from_raw_mode(listed.st_mode) == FileType::Symlink => {
            Err(refused(path, Refusal::Link))
        }
        Ok(_) => Ok(()),
        Err(errno) => Err(errno_error(path, errno)),
    }
}

fn outside_root(path: &Path) -> BankError {
    BankError::io(FileAction::Read, path)(io::Error::new(
        io::ErrorKind::InvalidInput,
        "outside the import root",
    ))
}

fn not_regular(path: &Path) -> BankError {
    InvalidInput::NotARegularFile {
        path: path.to_owned().into(),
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
    fn a_file_is_read_into_a_buffer_sized_from_its_length() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sized.bin");
        let length = 100_000;
        fs::write(&path, vec![7_u8; length]).unwrap();
        let bytes = read_regular_file(&path, 1 << 20).unwrap();
        assert_eq!(bytes.len(), length);
        assert!(bytes.capacity() <= length + 1, "capacity {}", bytes.capacity());
    }

    #[test]
    fn a_stated_length_past_the_limit_reserves_only_the_limit() {
        let limit = 1 << 20;
        let bytes = read_at_most(io::repeat(1), u64::MAX, limit).unwrap();
        assert_eq!(u64::try_from(bytes.len()).unwrap(), limit + 1);
        assert!(
            bytes.capacity() <= bytes.len() + 1,
            "capacity {}",
            bytes.capacity()
        );
    }

    #[test]
    fn a_sparse_terabyte_file_is_refused_as_too_large() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sparse.bin");
        File::create(&path).unwrap().set_len(1 << 40).unwrap();
        assert!(matches!(
            read_regular_file(&path, 1 << 20),
            Err(BankError::Input(InvalidInput::FileTooLarge {
                limit: 1_048_576,
                ..
            }))
        ));
    }

    #[test]
    fn a_read_close_to_its_stated_length_keeps_at_most_one_spare_byte() {
        let bytes = read_at_most(io::repeat(1).take(2048), 4096, 1 << 20).unwrap();
        assert_eq!(bytes.len(), 2048);
        assert!(bytes.capacity() <= 2049, "capacity {}", bytes.capacity());
    }

    #[test]
    fn a_read_shorter_than_its_stated_length_keeps_no_spare_buffer() {
        let bytes = read_at_most(io::repeat(1).take(1), 1 << 25, 1 << 26).unwrap();
        assert_eq!(bytes.len(), 1);
        assert!(bytes.capacity() <= 2, "capacity {}", bytes.capacity());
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
    fn a_file_reached_through_a_linked_folder_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("root");
        let outside = directory.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("image.bin"), b"abcd").unwrap();
        symlink(&outside, root.join("folder")).unwrap();
        assert!(matches!(
            HeldRoot::open(&root)
                .unwrap()
                .read(Path::new("folder/image.bin"), 4),
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ));
    }

    #[test]
    fn a_file_inside_the_root_is_read_through_its_folders() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("root");
        fs::create_dir_all(root.join("folder")).unwrap();
        fs::write(root.join("folder").join("image.bin"), b"abcd").unwrap();
        assert_eq!(
            HeldRoot::open(&root)
                .unwrap()
                .read(Path::new("folder/image.bin"), 4)
                .unwrap(),
            b"abcd"
        );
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
