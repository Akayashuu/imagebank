use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;
use std::os::unix::fs::MetadataExt;

use tempfile::NamedTempFile;

use crate::error::{BankError, FileAction, Refusal};
use crate::image::{ImageFormat, ImageHash, ImageInfo, MAX_IMAGE_BYTES};
use crate::private_file::{ensure_free_space, ensure_owned, open_no_follow, refused};

mod gc;

pub(crate) use gc::Garbage;

const TEMP_PREFIX: &str = ".tmp";

#[derive(Debug, Clone)]
pub(crate) struct BlobStore {
    root: PathBuf,
    #[cfg(test)]
    pub(crate) refuse_removal: bool,
    #[cfg(test)]
    pub(crate) after_shard_open: Option<fn(&Path)>,
}

/// What a garbage collection removed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GcReport {
    /// Blobs no image row referred to.
    pub blobs_removed: u64,
    /// Temporary files left by an interrupted write.
    pub temp_files_removed: u64,
    /// Bytes freed.
    pub bytes_freed: u64,
}

impl BlobStore {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            #[cfg(test)]
            refuse_removal: false,
            #[cfg(test)]
            after_shard_open: None,
        }
    }

    pub(crate) fn path(&self, hash: &ImageHash, format: ImageFormat) -> PathBuf {
        self.root
            .join(hash.shard())
            .join(format!("{hash}.{}", format.extension()))
    }

    pub(crate) fn put_all<'a>(
        &self,
        images: impl IntoIterator<Item = (&'a ImageInfo, &'a [u8])>,
        written: &mut Vec<ImageInfo>,
    ) -> Result<(), BankError> {
        let mut shards = BTreeSet::new();
        let mut created_shard = false;
        for (info, bytes) in images {
            if let Some(created) = self.write_new(info, bytes)? {
                shards.insert(info.hash.shard());
                created_shard |= created;
                written.push(info.clone());
            }
        }
        for directory in directories_to_sync(&self.root, &shards, created_shard) {
            let folder = if directory == self.root {
                fs::File::open(&directory).map_err(BankError::io(FileAction::Write, &directory))?
            } else {
                open_no_follow(&directory, FileAction::Write)?
            };
            folder
                .sync_all()
                .map_err(BankError::io(FileAction::Write, &directory))?;
        }
        Ok(())
    }

    pub(crate) fn remove(&self, info: &ImageInfo) -> Result<(), BankError> {
        let path = self.path(&info.hash, info.format);
        #[cfg(test)]
        if self.refuse_removal {
            return Err(BankError::io(FileAction::Remove, path)(io::Error::from(
                io::ErrorKind::PermissionDenied,
            )));
        }
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(BankError::io(FileAction::Remove, path)(error)),
        }
    }

    fn write_new(&self, info: &ImageInfo, bytes: &[u8]) -> Result<Option<bool>, BankError> {
        let path = self.path(&info.hash, info.format);
        let shard = self.root.join(info.hash.shard());
        fs::create_dir_all(&self.root).map_err(BankError::io(FileAction::CreateDir, &self.root))?;
        let created_shard = ensure_shard(&shard)?;
        if stored_intact(&path, &info.hash)? {
            return Ok(None);
        }
        ensure_free_space(&self.root, bytes.len())?;
        let mut temp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(&shard)
            .map_err(BankError::io(FileAction::Write, &shard))?;
        write_synced(&mut temp, bytes).map_err(BankError::io(FileAction::Write, temp.path()))?;
        temp.persist(&path)
            .map_err(|failure| BankError::io(FileAction::Write, &path)(failure.error))?;
        Ok(Some(created_shard))
    }

    pub(crate) fn read(&self, hash: &ImageHash, format: ImageFormat) -> Result<Vec<u8>, BankError> {
        let path = self.path(hash, format);
        let file = open_blob(&path)?;
        let bytes = read_capped(file, &path)?;
        if ImageHash::of(&bytes) == *hash {
            Ok(bytes)
        } else {
            Err(integrity(&path))
        }
    }

    pub(crate) fn open_verified(&self, hash: &ImageHash, format: ImageFormat) -> Result<fs::File, BankError> {
        let path = self.path(hash, format);
        let mut file = open_blob(&path)?;
        let length = file
            .metadata()
            .map_err(BankError::io(FileAction::Read, &path))?
            .len();
        if length > u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX) {
            return Err(too_large(&path));
        }
        let actual = ImageHash::of_reader(&mut file).map_err(BankError::io(FileAction::Read, &path))?;
        if actual != *hash {
            return Err(integrity(&path));
        }
        file.seek(SeekFrom::Start(0))
            .map_err(BankError::io(FileAction::Read, &path))?;
        Ok(file)
    }
}

fn ensure_shard(shard: &Path) -> Result<bool, BankError> {
    match fs::symlink_metadata(shard) {
        Ok(_) => plain_dir(shard).map(|()| false),
        Err(missing) if missing.kind() == io::ErrorKind::NotFound => create_shard(shard),
        Err(failure) => Err(BankError::io(FileAction::Read, shard)(failure)),
    }
}

fn create_shard(shard: &Path) -> Result<bool, BankError> {
    match fs::create_dir(shard) {
        Ok(()) => Ok(true),
        Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => plain_dir(shard).map(|()| false),
        Err(failure) => Err(BankError::io(FileAction::CreateDir, shard)(failure)),
    }
}

fn plain_dir(path: &Path) -> Result<(), BankError> {
    let metadata = fs::symlink_metadata(path).map_err(BankError::io(FileAction::Read, path))?;
    if metadata.file_type().is_symlink() {
        Err(refused(path, Refusal::Link))
    } else if metadata.is_dir() {
        ensure_owned(path, metadata.uid())
    } else {
        Err(refused(path, Refusal::NotADirectory))
    }
}

fn stored_intact(path: &Path, hash: &ImageHash) -> Result<bool, BankError> {
    let mut file = match open_no_follow(path, FileAction::Read) {
        Ok(file) => file,
        Err(BankError::Refused { .. }) => return Ok(false),
        Err(BankError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !file
        .metadata()
        .map_err(BankError::io(FileAction::Read, path))?
        .is_file()
    {
        return Ok(false);
    }
    let actual = ImageHash::of_reader(&mut file).map_err(BankError::io(FileAction::Read, path))?;
    if actual != *hash {
        return Ok(false);
    }
    file.set_modified(SystemTime::now())
        .map_err(BankError::io(FileAction::Write, path))?;
    Ok(true)
}

fn open_blob(path: &Path) -> Result<fs::File, BankError> {
    let file = open_no_follow(path, FileAction::Read)?;
    let is_file = file
        .metadata()
        .map_err(BankError::io(FileAction::Read, path))?
        .is_file();
    if is_file { Ok(file) } else { Err(integrity(path)) }
}

fn integrity(path: &Path) -> BankError {
    BankError::Integrity {
        path: path.to_owned(),
    }
}

fn too_large(path: &Path) -> BankError {
    BankError::io(FileAction::Read, path)(io::Error::new(
        io::ErrorKind::InvalidData,
        "the stored image is larger than the bank's limit",
    ))
}

fn read_capped(reader: impl Read, path: &Path) -> Result<Vec<u8>, BankError> {
    let mut bytes = Vec::new();
    reader
        .take(
            u64::try_from(MAX_IMAGE_BYTES)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        )
        .read_to_end(&mut bytes)
        .map_err(BankError::io(FileAction::Read, path))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(too_large(path));
    }
    Ok(bytes)
}

fn write_synced(temp: &mut NamedTempFile, bytes: &[u8]) -> io::Result<()> {
    temp.write_all(bytes)?;
    temp.as_file().sync_all()
}

fn directories_to_sync(root: &Path, shards: &BTreeSet<String>, created_shard: bool) -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = shards.iter().map(|shard| root.join(shard)).collect();
    if created_shard {
        directories.push(root.to_path_buf());
    }
    directories
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::os::fd::{AsFd, OwnedFd};
    use std::time::Duration;

    use rustix::fs::{Mode, OFlags, open};

    use super::*;
    use crate::image::fixture;

    fn put(store: &BlobStore, info: &ImageInfo, bytes: &[u8]) -> PathBuf {
        store.put_all([(info, bytes)], &mut Vec::new()).unwrap();
        store.path(&info.hash, info.format)
    }

    #[test]
    fn the_same_bytes_are_written_once_and_read_back() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::new(directory.path().join("blobs"));
        let bytes = fixture::png(8, 8, 1);
        let info = ImageInfo::read(&bytes).unwrap();
        let first = put(&store, &info, &bytes);
        let second = put(&store, &info, &bytes);
        assert_eq!(first, second);
        assert_eq!(store.read(&info.hash, info.format).unwrap(), bytes);
    }

    #[test]
    fn a_read_takes_at_most_one_byte_past_the_limit() {
        let mut reader = io::repeat(0).take(u64::try_from(4 * MAX_IMAGE_BYTES).unwrap());
        let error = read_capped(&mut reader, Path::new("blob")).unwrap_err();
        let consumed = u64::try_from(4 * MAX_IMAGE_BYTES)
            .unwrap()
            .saturating_sub(reader.limit());
        assert_eq!(consumed, u64::try_from(MAX_IMAGE_BYTES + 1).unwrap());
        assert!(
            matches!(error, BankError::Io { ref source, .. } if source.kind() == io::ErrorKind::InvalidData)
        );
    }

    #[test]
    fn a_stored_file_over_the_limit_is_refused_as_too_large_not_as_integrity() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::new(directory.path().join("blobs"));
        let bytes = fixture::png(8, 8, 1);
        let info = ImageInfo::read(&bytes).unwrap();
        let path = put(&store, &info, &bytes);
        fs::write(&path, vec![0_u8; MAX_IMAGE_BYTES + 1]).unwrap();
        assert!(matches!(
            store.read(&info.hash, info.format),
            Err(BankError::Io { ref source, .. }) if source.kind() == io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn garbage_collection_keeps_referenced_blobs_only() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::new(directory.path().join("blobs"));
        let kept = fixture::png(8, 8, 1);
        let dropped = fixture::png(8, 8, 2);
        let kept_info = ImageInfo::read(&kept).unwrap();
        let dropped_info = ImageInfo::read(&dropped).unwrap();
        put(&store, &kept_info, &kept);
        put(&store, &dropped_info, &dropped);
        let referenced = HashSet::from([kept_info.hash.to_string()]);
        let report = sweep(&store, &referenced, Duration::ZERO).unwrap();
        assert_eq!(report.blobs_removed, 1);
        assert!(store.path(&kept_info.hash, kept_info.format).is_file());
        assert!(!store.path(&dropped_info.hash, dropped_info.format).exists());
    }

    fn held_directory(path: &Path) -> OwnedFd {
        open(
            path,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY,
            Mode::empty(),
        )
        .unwrap()
    }

    fn sweep(
        store: &BlobStore,
        referenced: &HashSet<String>,
        min_age: Duration,
    ) -> Result<GcReport, BankError> {
        let mut report = GcReport::default();
        let blobs = held_directory(&store.root);
        for garbage in store.find_garbage(referenced, min_age, blobs.as_fd())? {
            garbage.remove(&mut report)?;
        }
        Ok(report)
    }

    #[test]
    fn writing_an_existing_blob_renews_its_age() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::new(directory.path().join("blobs"));
        let bytes = fixture::png(8, 8, 3);
        let info = ImageInfo::read(&bytes).unwrap();
        let path = put(&store, &info, &bytes);
        let two_hours_ago = SystemTime::now() - Duration::from_secs(7200);
        fs::File::open(&path)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
        put(&store, &info, &bytes);
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(SystemTime::now().duration_since(modified).unwrap() < Duration::from_secs(60));
    }

    #[cfg(unix)]
    #[test]
    fn garbage_collection_neither_follows_nor_deletes_through_a_symlink() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let blobs = directory.path().join("blobs");
        let outside = directory.path().join("outside");
        fs::create_dir_all(&blobs).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.png"), b"not ours").unwrap();
        fs::create_dir(blobs.join("cd")).unwrap();
        symlink(&outside, blobs.join("ab")).unwrap();
        symlink(outside.join("keep.png"), blobs.join("cd/ef.png")).unwrap();
        let report = sweep(&BlobStore::new(blobs.clone()), &HashSet::new(), Duration::ZERO).unwrap();
        assert_eq!(report.blobs_removed, 0);
        assert!(outside.join("keep.png").is_file());
        assert!(
            fs::symlink_metadata(blobs.join("ab"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(blobs.join("cd/ef.png"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_chunk_that_creates_a_shard_syncs_the_bank_root_once() {
        let root = Path::new("/blobs");
        let shards = BTreeSet::from(["ab".to_owned(), "cd".to_owned()]);
        assert_eq!(
            directories_to_sync(root, &shards, true),
            vec![root.join("ab"), root.join("cd"), root.to_path_buf()]
        );
    }

    #[test]
    fn a_chunk_that_writes_only_into_known_shards_leaves_the_bank_root_alone() {
        let root = Path::new("/blobs");
        let shards = BTreeSet::from(["ab".to_owned()]);
        assert_eq!(directories_to_sync(root, &shards, false), vec![root.join("ab")]);
    }
}
