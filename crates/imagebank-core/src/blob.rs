use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde::Serialize;

use crate::error::{BankError, FileAction};
use crate::file::read_at_most;
use crate::image::{ImageFormat, ImageHash, ImageInfo, MAX_IMAGE_BYTES};
use crate::private_file::ensure_free_space;
use crate::root::PinnedDir;

mod dirfd;
mod gc;

pub(crate) use gc::Garbage;

const TEMP_PREFIX: &str = ".tmp";

#[derive(Debug, Clone)]
pub(crate) struct BlobStore {
    directory: Arc<PinnedDir>,
    #[cfg(test)]
    pub(crate) refuse_removal: bool,
    #[cfg(test)]
    pub(crate) after_shard_open: Option<fn(&Path)>,
    #[cfg(test)]
    pub(crate) after_shard_check: Option<fn(&Path)>,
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
    pub(crate) fn new(directory: Arc<PinnedDir>) -> Self {
        Self {
            directory,
            #[cfg(test)]
            refuse_removal: false,
            #[cfg(test)]
            after_shard_open: None,
            #[cfg(test)]
            after_shard_check: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn open_at(root: &Path) -> Self {
        Self::new(Arc::new(PinnedDir::open_root(root).unwrap()))
    }

    pub(crate) fn root(&self) -> &Path {
        self.directory.display_path()
    }

    pub(crate) fn path(&self, hash: &ImageHash, format: ImageFormat) -> PathBuf {
        self.root().join(hash.shard()).join(file_name(hash, format))
    }

    pub(crate) fn put_all<'a>(
        &self,
        images: impl IntoIterator<Item = (&'a ImageInfo, &'a [u8])>,
        written: &mut Vec<ImageInfo>,
    ) -> Result<(), BankError> {
        let root = self.directory.descriptor();
        let mut shards: BTreeMap<String, OwnedFd> = BTreeMap::new();
        let mut synced = BTreeSet::new();
        let mut created_shard = false;
        for (info, bytes) in images {
            let name = info.hash.shard();
            let shard = match shards.entry(name.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let (descriptor, created) = dirfd::open_shard_for_write(root, self.root(), &name)?;
                    created_shard |= created;
                    #[cfg(test)]
                    if let Some(hook) = self.after_shard_check {
                        hook(&self.root().join(&name));
                    }
                    entry.insert(descriptor)
                }
            };
            if self.write_new(root, shard.as_fd(), &name, info, bytes)? {
                synced.insert(name);
                written.push(info.clone());
            }
        }
        for name in &synced {
            if let Some(shard) = shards.get(name) {
                dirfd::sync(shard.as_fd(), &self.root().join(name))?;
            }
        }
        if created_shard {
            dirfd::sync(root, self.root())?;
        }
        Ok(())
    }

    pub(crate) fn remove(&self, info: &ImageInfo) -> Result<(), BankError> {
        #[cfg(test)]
        if self.refuse_removal {
            let path = self.path(&info.hash, info.format);
            return Err(BankError::io(FileAction::Remove, path)(io::Error::from(
                io::ErrorKind::PermissionDenied,
            )));
        }
        dirfd::remove_stored(
            self.directory.descriptor(),
            self.root(),
            &info.hash.shard(),
            &file_name(&info.hash, info.format),
        )
    }

    fn write_new(
        &self,
        root: BorrowedFd<'_>,
        shard: BorrowedFd<'_>,
        name: &str,
        info: &ImageInfo,
        bytes: &[u8],
    ) -> Result<bool, BankError> {
        let file = file_name(&info.hash, info.format);
        let shard_path = self.root().join(name);
        let path = shard_path.join(&file);
        if stored_intact(shard, &file, &info.hash, &path)? {
            return Ok(false);
        }
        ensure_free_space(self.directory.pinned_path(), bytes.len())?;
        dirfd::store(root, shard, name, &file, bytes, &shard_path)?;
        Ok(true)
    }

    pub(crate) fn read(&self, hash: &ImageHash, format: ImageFormat) -> Result<Vec<u8>, BankError> {
        let path = self.path(hash, format);
        let opened = self.open_stored(hash, format)?;
        let bytes = read_capped(opened.file, opened.metadata.len(), &path)?;
        if ImageHash::of(&bytes) == *hash {
            Ok(bytes)
        } else {
            Err(integrity(&path))
        }
    }

    pub(crate) fn open_verified(&self, hash: &ImageHash, format: ImageFormat) -> Result<fs::File, BankError> {
        let path = self.path(hash, format);
        let dirfd::OpenedFile { mut file, metadata } = self.open_stored(hash, format)?;
        if metadata.len() > u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX) {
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

    fn open_stored(&self, hash: &ImageHash, format: ImageFormat) -> Result<dirfd::OpenedFile, BankError> {
        let path = self.path(hash, format);
        let shard = dirfd::open_shard_for_read(self.directory.descriptor(), self.root(), &hash.shard())?;
        let opened = dirfd::open_file(shard.as_fd(), &file_name(hash, format), &path)?;
        if opened.metadata.is_file() {
            Ok(opened)
        } else {
            Err(integrity(&path))
        }
    }
}

fn file_name(hash: &ImageHash, format: ImageFormat) -> String {
    format!("{hash}.{}", format.extension())
}

fn stored_intact(
    shard: BorrowedFd<'_>,
    file: &str,
    hash: &ImageHash,
    path: &Path,
) -> Result<bool, BankError> {
    let dirfd::OpenedFile { mut file, metadata } = match dirfd::open_file(shard, file, path) {
        Ok(opened) => opened,
        Err(BankError::Refused { .. }) => return Ok(false),
        Err(BankError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() {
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

fn integrity(path: &Path) -> BankError {
    BankError::Integrity {
        path: path.to_owned().into(),
    }
}

fn too_large(path: &Path) -> BankError {
    BankError::io(FileAction::Read, path)(io::Error::new(
        io::ErrorKind::InvalidData,
        "the stored image is larger than the bank's limit",
    ))
}

fn read_capped(reader: impl Read, stored_length: u64, path: &Path) -> Result<Vec<u8>, BankError> {
    let limit = u64::try_from(MAX_IMAGE_BYTES).unwrap_or(u64::MAX);
    let bytes = read_at_most(reader, stored_length, limit).map_err(BankError::io(FileAction::Read, path))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(too_large(path));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::Duration;

    use rustix::fs::{Mode, OFlags, open};

    use super::*;
    use crate::error::Refusal;
    use crate::image::fixture;

    fn put(store: &BlobStore, info: &ImageInfo, bytes: &[u8]) -> PathBuf {
        store.put_all([(info, bytes)], &mut Vec::new()).unwrap();
        store.path(&info.hash, info.format)
    }

    #[test]
    fn the_same_bytes_are_written_once_and_read_back() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::open_at(&directory.path().join("blobs"));
        let bytes = fixture::png(8, 8, 1);
        let info = ImageInfo::read(&bytes).unwrap();
        let first = put(&store, &info, &bytes);
        let second = put(&store, &info, &bytes);
        assert_eq!(first, second);
        assert_eq!(store.read(&info.hash, info.format).unwrap(), bytes);
    }

    #[test]
    fn a_read_buffer_is_sized_from_the_stored_length() {
        let length = 100_000_usize;
        let reader = io::repeat(1).take(u64::try_from(length).unwrap());
        let bytes = read_capped(reader, u64::try_from(length).unwrap(), Path::new("blob")).unwrap();
        assert_eq!(bytes.len(), length);
        assert!(bytes.capacity() <= length + 1, "capacity {}", bytes.capacity());
    }

    #[test]
    fn a_blob_shorter_than_its_stored_length_keeps_no_spare_buffer() {
        let stated = u64::try_from(MAX_IMAGE_BYTES).unwrap();
        let bytes = read_capped(io::repeat(1).take(1), stated, Path::new("blob")).unwrap();
        assert_eq!(bytes.len(), 1);
        assert!(bytes.capacity() <= 2, "capacity {}", bytes.capacity());
    }

    #[test]
    fn a_read_takes_at_most_one_byte_past_the_limit() {
        let mut reader = io::repeat(0).take(u64::try_from(4 * MAX_IMAGE_BYTES).unwrap());
        let error = read_capped(&mut reader, 0, Path::new("blob")).unwrap_err();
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
        let store = BlobStore::open_at(&directory.path().join("blobs"));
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
        let store = BlobStore::open_at(&directory.path().join("blobs"));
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
        let blobs = held_directory(store.root());
        let mut walk = store.garbage_walk(min_age, blobs.as_fd())?;
        for garbage in walk.next_batch(usize::MAX)? {
            if garbage.is_temp() || !referenced.contains(garbage.stem()) {
                garbage.remove(&mut report)?;
            }
        }
        Ok(report)
    }

    #[test]
    fn writing_an_existing_blob_renews_its_age() {
        let directory = tempfile::tempdir().unwrap();
        let store = BlobStore::open_at(&directory.path().join("blobs"));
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
        let report = sweep(&BlobStore::open_at(&blobs), &HashSet::new(), Duration::ZERO).unwrap();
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
    fn a_remove_through_a_shard_swapped_for_a_link_leaves_the_victim_alone() {
        let directory = tempfile::tempdir().unwrap();
        let outside = directory.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let blobs = directory.path().join("blobs");
        let store = BlobStore::open_at(&blobs);
        let bytes = fixture::png(8, 8, 4);
        let info = ImageInfo::read(&bytes).unwrap();
        store
            .put_all([(&info, bytes.as_slice())], &mut Vec::new())
            .unwrap();
        let victim = outside.join(file_name(&info.hash, info.format));
        fs::write(&victim, b"victim").unwrap();
        swap_shard_for_link_to_outside(&blobs.join(info.hash.shard()));
        assert!(store.remove(&info).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"victim");
    }

    fn swap_shard_for_link_to_outside(shard: &Path) {
        use std::os::unix::fs::symlink;
        let Some(directory) = shard.parent().and_then(Path::parent) else {
            return;
        };
        fs::rename(shard, directory.join("moved")).unwrap();
        symlink(directory.join("outside"), shard).unwrap();
    }

    #[test]
    fn a_shard_swapped_for_a_link_before_its_write_is_refused_and_writes_nothing_behind_it() {
        let directory = tempfile::tempdir().unwrap();
        let outside = directory.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let mut store = BlobStore::open_at(&directory.path().join("blobs"));
        store.after_shard_check = Some(swap_shard_for_link_to_outside);
        let bytes = fixture::png(8, 8, 3);
        let info = ImageInfo::read(&bytes).unwrap();
        let outcome = store.put_all([(&info, bytes.as_slice())], &mut Vec::new());
        assert!(matches!(
            outcome,
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}
