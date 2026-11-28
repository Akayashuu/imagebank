use std::path::PathBuf;

/// The host directory and OS text every sample is built from.
#[derive(Debug, Clone, Copy)]
pub struct HostText;

impl HostText {
    /// The directory no reply may name.
    pub const DIRECTORY: &'static str = "/srv/host-secret";

    /// The OS text no reply may carry.
    pub const OS_TEXT: &'static str = "os error 13";

    const MARKERS: [&'static str; 4] = [Self::DIRECTORY, "host-secret", Self::OS_TEXT, "Permission denied"];

    /// A path to `file` under the host directory.
    pub fn path(file: &str) -> PathBuf {
        PathBuf::from(Self::DIRECTORY).join(file)
    }

    /// The first host marker `rendered` carries, if any.
    pub fn leaked_in(rendered: &str) -> Option<&'static str> {
        Self::MARKERS.into_iter().find(|marker| rendered.contains(marker))
    }
}
