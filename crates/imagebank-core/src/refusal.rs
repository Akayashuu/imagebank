use std::fmt;

/// Why the bank refuses a path in its data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The path is a symbolic link, which the bank never follows.
    Link,
    /// The path is not a directory.
    NotADirectory,
    /// The path belongs to another user than the one running the bank.
    NotOwned,
    /// The path was replaced after the bank opened it, so its lock would not exclude the bank's own.
    Replaced,
    /// The path is on a network filesystem, whose locks and renames the bank cannot rely on.
    NetworkFilesystem,
    /// The path is not a regular file, so it cannot be the bank's database.
    NotRegular,
    /// The path has another name in the filesystem, so writing it would write that name too.
    Linked,
    /// The path is readable or writable by users other than its owner.
    NotPrivate,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Link => "is a symbolic link",
            Self::NotADirectory => "is not a directory",
            Self::NotOwned => "is not owned by the current user",
            Self::Replaced => "was replaced while the bank was open",
            Self::NetworkFilesystem => "is on a network filesystem, which the bank does not support",
            Self::NotRegular => "is not a regular file",
            Self::Linked => "has another name in the filesystem",
            Self::NotPrivate => "is not private to its owner",
        })
    }
}
