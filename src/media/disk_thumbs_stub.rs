//! No-op stand-in for the disk thumbnail cache when the `disk-thumbs`
//! cargo feature is disabled. Same API, does nothing, so call sites stay
//! free of cfg noise.

use std::ffi::OsStr;
use std::path::Path;

use super::stamp::Stamp;
use crate::media::ThumbData;

#[derive(Debug, Clone)]
pub struct DiskThumbs;

impl DiskThumbs {
    pub fn create(_enabled: bool) -> Option<Self> {
        None
    }

    pub fn load(&self, _container: &Path, _name: &OsStr, _stamp: Stamp) -> Option<ThumbData> {
        None
    }

    pub fn refresh(&self, _container: &Path, _name: &OsStr, _stamp: Stamp) -> bool {
        false
    }

    #[cfg(feature = "gallery")]
    pub fn original_size(&self, _: &Path, _: &OsStr, _: Stamp) -> Option<(u32, u32)> {
        None
    }

    pub fn store(&self, _container: &Path, _name: &OsStr, _stamp: Stamp, _thumb: &ThumbData) {}

    pub fn reconcile<'a>(
        &self,
        _container: &Path,
        _live_names: impl IntoIterator<Item = &'a OsStr>,
    ) {
    }

    pub fn remove(&self, _container: &Path, _name: &OsStr) {}

    pub fn tidy(&self) {}

    pub fn total_size(&self) -> u64 {
        0
    }
}

pub fn store_size_on_disk() -> u64 {
    0
}
