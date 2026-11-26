use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tempfile::NamedTempFile;

use crate::error::{BankError, FileAction};
use crate::image::{ImageFormat, ImageHash, ImageInfo};

const TEMP_PREFIX: &str = ".tmp";

/// Immutable image files named by their SHA-256, under `<data>/blobs`.
#[derive(Debug, Clone)]
pub(crate) struct BlobStore {
    root: PathBuf,
    #[cfg(test)]
    pub(crate) refuse_removal: bool,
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
            fs::File::open(&directory)
                .and_then(|handle| handle.sync_all())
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
        if path.is_file() {
            Self::renew(&path)?;
            return Ok(None);
        }
        let shard = self.root.join(info.hash.shard());
        let created_shard = !shard.is_dir();
        fs::create_dir_all(&shard).map_err(BankError::io(FileAction::CreateDir, &shard))?;
        let mut temp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(&shard)
            .map_err(BankError::io(FileAction::Write, &shard))?;
        write_synced(&mut temp, bytes).map_err(BankError::io(FileAction::Write, temp.path()))?;
        temp.persist(&path)
            .map_err(|failure| BankError::io(FileAction::Write, &path)(failure.error))?;
        Ok(Some(created_shard))
    }

    fn renew(path: &Path) -> Result<(), BankError> {
        fs::File::open(path)
            .and_then(|file| file.set_modified(SystemTime::now()))
            .map_err(BankError::io(FileAction::Write, path))
    }

    pub(crate) fn read(&self, hash: &ImageHash, format: ImageFormat) -> Result<Vec<u8>, BankError> {
        let path = self.path(hash, format);
        fs::read(&path).map_err(BankError::io(FileAction::Read, path))
    }

    pub(crate) fn collect_garbage(
        &self,
        referenced: &HashSet<String>,
        min_age: Duration,
    ) -> Result<GcReport, BankError> {
        let mut report = GcReport::default();
        if !self.root.is_dir() {
            return Ok(report);
        }
        for shard in list(&self.root)? {
            if is_plain_dir(&shard) {
                for file in list(&shard)? {
                    if is_plain_file(&file) {
                        Self::collect_file(&file, referenced, min_age, &mut report)?;
                    }
                }
            }
        }
        Ok(report)
    }

    fn collect_file(
        file: &Path,
        referenced: &HashSet<String>,
        min_age: Duration,
        report: &mut GcReport,
    ) -> Result<(), BankError> {
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let is_temp = name.starts_with(TEMP_PREFIX);
        let stem = name.split('.').next().unwrap_or_default();
        let removable = (is_temp || !referenced.contains(stem)) && is_older_than(file, min_age);
        if !removable {
            return Ok(());
        }
        let size = fs::metadata(file).map_or(0, |metadata| metadata.len());
        fs::remove_file(file).map_err(BankError::io(FileAction::Remove, file))?;
        report.bytes_freed = report.bytes_freed.saturating_add(size);
        if is_temp {
            report.temp_files_removed = report.temp_files_removed.saturating_add(1);
        } else {
            report.blobs_removed = report.blobs_removed.saturating_add(1);
        }
        Ok(())
    }
}

fn write_synced(temp: &mut NamedTempFile, bytes: &[u8]) -> io::Result<()> {
    temp.write_all(bytes)?;
    temp.as_file().sync_all()
}

fn is_older_than(file: &Path, min_age: Duration) -> bool {
    fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= min_age)
}

fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn list(directory: &Path) -> Result<Vec<PathBuf>, BankError> {
    let entries = fs::read_dir(directory).map_err(BankError::io(FileAction::List, directory))?;
    entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()
        .map_err(BankError::io(FileAction::List, directory))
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
        let report = store.collect_garbage(&referenced, Duration::ZERO).unwrap();
        assert_eq!(report.blobs_removed, 1);
        assert!(store.path(&kept_info.hash, kept_info.format).is_file());
        assert!(!store.path(&dropped_info.hash, dropped_info.format).exists());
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
        let report = BlobStore::new(blobs.clone())
            .collect_garbage(&HashSet::new(), Duration::ZERO)
            .unwrap();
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
