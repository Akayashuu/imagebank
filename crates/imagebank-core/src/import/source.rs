use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Component;
use std::path::{Path, PathBuf};

use thiserror::Error;
use walkdir::{DirEntry, WalkDir};

use crate::image::ImageFormat;

/// Why a file inside the import folder cannot be taken.
#[derive(Debug, Error)]
pub(super) enum SourceError {
    /// The path is a symbolic link, and links are never followed.
    #[error("a symbolic link, links are never followed")]
    Link,
    /// The path is a folder, a socket, a pipe or a device.
    #[error("not a regular file")]
    NotRegular,
    /// The file cannot be opened or read.
    #[error("cannot be read")]
    Io(#[from] io::Error),
}

/// The files of one batch folder, paths relative to that folder, links apart.
#[derive(Debug, Default)]
pub(super) struct Scan {
    pub(super) images: Vec<String>,
    pub(super) links: Vec<PathBuf>,
}

/// Reads a regular file as text, without following a link; `None` when it does not exist.
pub(super) fn read_regular_text(path: &Path) -> Result<Option<String>, SourceError> {
    let Some(mut file) = open_regular(path)? else {
        return Ok(None);
    };
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(Some(text))
}

fn open_regular(path: &Path) -> Result<Option<File>, SourceError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if metadata.file_type().is_symlink() {
        return Err(SourceError::Link);
    }
    if !metadata.is_file() {
        return Err(SourceError::NotRegular);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    no_follow(&mut options);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(SourceError::NotRegular);
    }
    Ok(Some(file))
}

#[cfg(unix)]
fn no_follow(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
}

#[cfg(not(unix))]
fn no_follow(_options: &mut OpenOptions) {}

pub(super) fn is_present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub(super) fn scan(directory: &Path) -> Scan {
    let mut scan = Scan::default();
    for entry in walk(directory) {
        let Ok(relative) = entry.path().strip_prefix(directory) else {
            continue;
        };
        if entry.path_is_symlink() {
            scan.links.push(relative.to_path_buf());
        } else if is_image(&entry) {
            scan.images.push(slash_path(relative));
        }
    }
    scan
}

pub(super) fn holds_images(directory: &Path) -> bool {
    walk(directory).any(|entry| is_image(&entry))
}

fn walk(directory: &Path) -> impl Iterator<Item = DirEntry> {
    WalkDir::new(directory)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
}

fn is_image(entry: &DirEntry) -> bool {
    entry.file_type().is_file() && ImageFormat::has_image_extension(&entry.file_name().to_string_lossy())
}

fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}
