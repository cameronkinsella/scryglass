//! Tells one version of a file from another.

use std::fs::{self, Metadata};
use std::path::Path;
use std::time::SystemTime;

/// The date and size a file had. What was made from the file is saved with it,
/// and no longer fits once either changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// In nanoseconds since 1970, or 0 without a date.
    pub modified: u64,
    pub bytes: u64,
}

impl Stamp {
    #[cfg(feature = "disk-thumbs")]
    pub const LEN: usize = 16;

    /// Blocking, run on a worker.
    pub fn of(path: &Path) -> Option<Self> {
        Some(Self::from_metadata(&fs::metadata(path).ok()?))
    }

    pub fn from_metadata(meta: &Metadata) -> Self {
        let since = |date: SystemTime| date.duration_since(SystemTime::UNIX_EPOCH).ok();
        let modified = meta.modified().ok().and_then(since);
        Self {
            modified: modified.map_or(0, |since| since.as_nanos() as u64),
            bytes: meta.len(),
        }
    }

    #[cfg(feature = "disk-thumbs")]
    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let both = u128::from(self.modified) | u128::from(self.bytes) << 64;
        both.to_le_bytes()
    }
}

#[cfg(all(test, feature = "disk-thumbs"))]
impl Stamp {
    pub fn new(modified: u64, bytes: u64) -> Self {
        Self { modified, bytes }
    }
}
