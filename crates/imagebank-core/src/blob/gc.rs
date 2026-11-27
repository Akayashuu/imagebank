use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat, fstat, openat, statat, unlinkat};
use rustix::io::Errno;

use super::{BlobStore, GcReport, TEMP_PREFIX};
use crate::error::{BankError, FileAction};
use crate::private_file::{ensure_owned, errno_error};

const LISTING_CHUNK: usize = 1024;

pub(crate) struct Garbage {
    shard: Rc<OwnedFd>,
    shard_path: PathBuf,
    name: String,
    min_age: Duration,
}

impl Garbage {
    pub(crate) fn stem(&self) -> &str {
        self.name.split('.').next().unwrap_or_default()
    }

    pub(crate) fn is_temp(&self) -> bool {
        self.name.starts_with(TEMP_PREFIX)
    }

    pub(crate) fn remove(&self, report: &mut GcReport) -> Result<(), BankError> {
        let path = self.shard_path.join(&self.name);
        let listed = match statat(&*self.shard, &self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(listed) => listed,
            Err(Errno::NOENT) => return Ok(()),
            Err(errno) => return Err(errno_error(&path, errno)),
        };
        if FileType::from_raw_mode(listed.st_mode) != FileType::RegularFile
            || !is_older_than(&listed, self.min_age)
        {
            return Ok(());
        }
        match unlinkat(&*self.shard, &self.name, AtFlags::empty()) {
            Ok(()) => {}
            Err(Errno::NOENT) => return Ok(()),
            Err(errno) => return Err(BankError::io(FileAction::Remove, &path)(io::Error::from(errno))),
        }
        report.bytes_freed = report
            .bytes_freed
            .saturating_add(u64::try_from(listed.st_size).unwrap_or_default());
        if self.is_temp() {
            report.temp_files_removed = report.temp_files_removed.saturating_add(1);
        } else {
            report.blobs_removed = report.blobs_removed.saturating_add(1);
        }
        Ok(())
    }
}

impl BlobStore {
    pub(crate) fn garbage_walk<'a>(
        &'a self,
        min_age: Duration,
        blobs: BorrowedFd<'a>,
    ) -> Result<GarbageWalk<'a>, BankError> {
        let shards = Listing::open(blobs, self.root())?;
        Ok(GarbageWalk {
            blobs,
            root: self.root(),
            min_age,
            shards,
            shard: None,
            #[cfg(test)]
            after_shard_open: self.after_shard_open,
        })
    }
}

pub(crate) struct GarbageWalk<'a> {
    blobs: BorrowedFd<'a>,
    root: &'a Path,
    min_age: Duration,
    shards: Listing,
    shard: Option<Shard>,
    #[cfg(test)]
    after_shard_open: Option<fn(&Path)>,
}

struct Shard {
    descriptor: Rc<OwnedFd>,
    path: PathBuf,
    listing: Listing,
}

struct Listing {
    directory: Dir,
    path: PathBuf,
    names: VecDeque<String>,
}

impl Listing {
    fn open(directory: impl AsFd, path: &Path) -> Result<Self, BankError> {
        let directory = Dir::read_from(directory).map_err(|errno| errno_error(path, errno))?;
        Ok(Self {
            directory,
            path: path.to_owned(),
            names: VecDeque::new(),
        })
    }

    fn next_name(&mut self) -> Result<Option<String>, BankError> {
        if self.names.is_empty() {
            self.fill()?;
        }
        Ok(self.names.pop_front())
    }

    fn fill(&mut self) -> Result<(), BankError> {
        while self.names.len() < LISTING_CHUNK {
            let Some(entry) = self.directory.next() else {
                break;
            };
            let entry = entry.map_err(|errno| errno_error(&self.path, errno))?;
            if let Some(name) = entry
                .file_name()
                .to_str()
                .ok()
                .filter(|name| *name != "." && *name != "..")
            {
                self.names.push_back(name.to_owned());
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn buffered(&self) -> usize {
        self.names.len()
    }
}

impl GarbageWalk<'_> {
    pub(crate) fn next_batch(&mut self, limit: usize) -> Result<Vec<Garbage>, BankError> {
        let mut batch = Vec::new();
        while batch.len() < limit {
            if self.shard.is_none() && !self.next_shard()? {
                break;
            }
            let Some(shard) = self.shard.as_mut() else {
                break;
            };
            let Some(name) = shard.listing.next_name()? else {
                self.shard = None;
                continue;
            };
            if let Some(garbage) = candidate(&shard.descriptor, &shard.path, name, self.min_age)? {
                batch.push(garbage);
            }
        }
        Ok(batch)
    }

    #[cfg(test)]
    fn buffered_names(&self) -> usize {
        self.shard.as_ref().map_or(0, |shard| shard.listing.buffered())
    }

    fn next_shard(&mut self) -> Result<bool, BankError> {
        while let Some(shard) = self.shards.next_name()? {
            let path = self.root.join(&shard);
            let Some(descriptor) = open_shard(self.blobs, &shard, &path)? else {
                continue;
            };
            #[cfg(test)]
            if let Some(hook) = self.after_shard_open {
                hook(&path);
            }
            let listing = Listing::open(&descriptor, &path)?;
            self.shard = Some(Shard {
                descriptor: Rc::new(descriptor),
                path,
                listing,
            });
            return Ok(true);
        }
        Ok(false)
    }
}

fn ensure_owned_fd(path: &Path, fd: &OwnedFd) -> Result<(), BankError> {
    let stat = fstat(fd).map_err(|errno| errno_error(path, errno))?;
    ensure_owned(path, stat.st_uid)
}

fn directory_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY
}

fn open_shard(blobs: BorrowedFd<'_>, shard: &str, path: &Path) -> Result<Option<OwnedFd>, BankError> {
    let listed = match statat(blobs, shard, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) => listed,
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(errno_error(path, errno)),
    };
    if FileType::from_raw_mode(listed.st_mode) != FileType::Directory {
        return Ok(None);
    }
    match openat(blobs, shard, directory_flags(), Mode::empty()) {
        Ok(fd) => ensure_owned_fd(path, &fd).map(|()| Some(fd)),
        Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => Ok(None),
        Err(errno) => Err(errno_error(path, errno)),
    }
}

fn candidate(
    shard: &Rc<OwnedFd>,
    shard_path: &Path,
    name: String,
    min_age: Duration,
) -> Result<Option<Garbage>, BankError> {
    let path = shard_path.join(&name);
    let listed = match statat(&**shard, &name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(listed) => listed,
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(errno_error(&path, errno)),
    };
    if FileType::from_raw_mode(listed.st_mode) != FileType::RegularFile || !is_older_than(&listed, min_age) {
        return Ok(None);
    }
    Ok(Some(Garbage {
        shard: Rc::clone(shard),
        shard_path: shard_path.to_owned(),
        name,
        min_age,
    }))
}

fn is_older_than(listed: &Stat, min_age: Duration) -> bool {
    let Ok(seconds) = u64::try_from(listed.st_mtime) else {
        return false;
    };
    let Some(modified) = UNIX_EPOCH.checked_add(Duration::from_secs(seconds)) else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= min_age)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::time::Duration;

    use rustix::fs::{Mode, open};
    use tempfile::TempDir;

    use super::super::{BlobStore, GcReport};
    use super::LISTING_CHUNK;

    fn held_directory(path: &Path) -> OwnedFd {
        open(path, super::directory_flags(), Mode::empty()).unwrap()
    }

    fn swap_shard_for_link_to_outside(shard: &Path) {
        let Some(directory) = shard.parent().and_then(Path::parent) else {
            return;
        };
        let moved = directory.join("moved");
        let outside = directory.join("outside");
        fs::rename(shard, &moved).unwrap();
        symlink(&outside, shard).unwrap();
    }

    #[test]
    fn a_shard_swapped_for_a_link_during_gc_is_not_followed_for_removal() {
        let directory = TempDir::new().unwrap();
        let blobs = directory.path().join("blobs");
        fs::create_dir_all(blobs.join("ab")).unwrap();
        fs::write(blobs.join("ab").join("abcdef.png"), b"stored").unwrap();
        let outside = directory.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("abcdef.png"), b"outside").unwrap();
        let mut store = BlobStore::open_at(&blobs);
        store.after_shard_open = Some(swap_shard_for_link_to_outside);
        let mut report = GcReport::default();
        let held = held_directory(&blobs);
        let mut walk = store.garbage_walk(Duration::ZERO, held.as_fd()).unwrap();
        for garbage in walk.next_batch(usize::MAX).unwrap() {
            garbage.remove(&mut report).unwrap();
        }
        assert_eq!(fs::read(outside.join("abcdef.png")).unwrap(), b"outside");
    }

    #[test]
    fn a_shard_is_listed_a_chunk_at_a_time_not_as_a_whole() {
        let directory = TempDir::new().unwrap();
        let blobs = directory.path().join("blobs");
        let shard = blobs.join("ab");
        fs::create_dir_all(&shard).unwrap();
        for index in 0..LISTING_CHUNK * 3 {
            fs::write(shard.join(format!("{index:064x}.png")), b"stored").unwrap();
        }
        let store = BlobStore::open_at(&blobs);
        let held = held_directory(&blobs);
        let mut walk = store.garbage_walk(Duration::ZERO, held.as_fd()).unwrap();
        assert_eq!(walk.next_batch(1).unwrap().len(), 1);
        assert!(walk.buffered_names() <= LISTING_CHUNK);
    }

    #[test]
    fn a_shard_larger_than_one_chunk_is_emptied_without_skipping_an_entry() {
        let directory = TempDir::new().unwrap();
        let blobs = directory.path().join("blobs");
        let shard = blobs.join("ab");
        fs::create_dir_all(&shard).unwrap();
        let count = LISTING_CHUNK * 5 + 7;
        for index in 0..count {
            fs::write(shard.join(format!("{index:064x}.png")), b"stored").unwrap();
        }
        let store = BlobStore::open_at(&blobs);
        let held = held_directory(&blobs);
        let mut walk = store.garbage_walk(Duration::ZERO, held.as_fd()).unwrap();
        let mut report = GcReport::default();
        loop {
            let batch = walk.next_batch(LISTING_CHUNK / 3).unwrap();
            if batch.is_empty() {
                break;
            }
            for garbage in batch {
                garbage.remove(&mut report).unwrap();
            }
        }
        assert_eq!(report.blobs_removed, u64::try_from(count).unwrap());
        assert_eq!(fs::read_dir(&shard).unwrap().count(), 0);
    }

    #[test]
    fn the_blobs_are_listed_through_the_held_blobs_folder() {
        let directory = TempDir::new().unwrap();
        let data = directory.path().join("data");
        fs::create_dir_all(data.join("blobs").join("ab")).unwrap();
        fs::write(data.join("blobs").join("ab").join("abcdef.png"), b"old").unwrap();
        let held = held_directory(&data.join("blobs"));
        fs::rename(&data, directory.path().join("moved")).unwrap();
        fs::create_dir_all(data.join("blobs").join("ab")).unwrap();
        let store = BlobStore::open_at(&data.join("blobs"));
        let mut walk = store.garbage_walk(Duration::ZERO, held.as_fd()).unwrap();
        assert_eq!(walk.next_batch(usize::MAX).unwrap().len(), 1);
    }
}
