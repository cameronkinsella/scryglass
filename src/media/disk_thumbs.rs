//! The filmstrip's thumbnails in a [`DiskStore`] (cargo feature
//! `disk-thumbs`).
//!
//! Data of an entry: the image's true size, then the thumbnail as QOI.
//! Everything here blocks, so run it on a worker.

use std::ffi::OsStr;
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::disk_store::{self, DiskStore, Format};
use super::stamp::Stamp;
use crate::media::ThumbData;

const FORMAT: Format = Format {
    extension: "sgt",
    mark: *b"SGT3",
};

const LIMIT_BYTES: u64 = 512 * 1024 * 1024;

/// Handle to the saved thumbnails. Cheap to clone.
#[derive(Debug, Clone)]
pub struct DiskThumbs(DiskStore);

impl Deref for DiskThumbs {
    type Target = DiskStore;

    fn deref(&self) -> &DiskStore {
        &self.0
    }
}

impl DiskThumbs {
    /// The store in its usual place, or `None` when disabled by config or when
    /// its folder can't be created.
    pub fn create(enabled: bool) -> Option<Self> {
        let root = enabled.then(store_root)??;
        fs::create_dir_all(&root).ok()?;
        Some(Self::at(root))
    }

    pub fn at(root: PathBuf) -> Self {
        let store = DiskStore::new(root, FORMAT, LIMIT_BYTES, Arc::default());
        Self(store)
    }

    /// The thumbnail of this version of a file.
    pub fn load(&self, container: &Path, name: &OsStr, stamp: Stamp) -> Option<ThumbData> {
        self.0.load(container, name, stamp, decode)
    }

    /// The true size of the image a saved thumbnail previews.
    #[cfg(feature = "gallery")]
    pub fn original_size(
        &self,
        container: &Path,
        name: &OsStr,
        stamp: Stamp,
    ) -> Option<(u32, u32)> {
        let size = disk_store::size_from_bytes(self.peek(container, name, stamp)?);
        (size.0 > 0 && size.1 > 0).then_some(size)
    }

    pub fn store(&self, container: &Path, name: &OsStr, stamp: Stamp, thumb: &ThumbData) {
        if let Some(data) = encode(thumb) {
            self.0.store(container, name, stamp, &data);
        }
    }
}

/// Whether or not the store is enabled: `<exe>/data/thumbs` in a portable
/// install, else under the OS cache dir.
pub(super) fn store_root() -> Option<PathBuf> {
    match crate::config::data_dir() {
        crate::config::DataDir::Portable(data) => Some(data.join("thumbs")),
        _ => Some(dirs::cache_dir()?.join("scryglass").join("thumbs")),
    }
}

/// On-disk store size, even when the setting is off (the store survives it).
pub fn store_size_on_disk() -> u64 {
    store_root().map_or(0, |root| disk_store::size_of(&root))
}

fn encode(thumb: &ThumbData) -> Option<Vec<u8>> {
    let mut data = disk_store::size_to_bytes(thumb.original_size).to_vec();
    disk_store::write_pixels(&mut data, (thumb.width, thumb.height), &thumb.pixels)?;
    Some(data)
}

fn decode(data: &[u8]) -> Option<ThumbData> {
    let (size, qoi) = data.split_first_chunk()?;
    let ((width, height), pixels) = disk_store::read_pixels(qoi)?;
    Some(ThumbData {
        width,
        height,
        pixels,
        original_size: disk_store::size_from_bytes(*size),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn a_thumbnail_comes_back_as_it_was_saved() {
        let dir = TempDir::new().unwrap();
        let thumbs = DiskThumbs::at(dir.path().join("thumbs"));
        let (folder, name) = (Path::new("photos"), OsStr::new("a.jpg"));
        let (now, later) = (Stamp::new(1, 1), Stamp::new(2, 1));
        let thumb = ThumbData {
            width: 8,
            height: 4,
            pixels: (0..8 * 4 * 4).collect(),
            original_size: (80, 40),
        };
        thumbs.store(folder, name, now, &thumb);
        let loaded = thumbs.load(folder, name, now).unwrap();
        assert_eq!((loaded.width, loaded.height), (8, 4));
        assert_eq!(loaded.original_size, (80, 40));
        assert_eq!(loaded.pixels, thumb.pixels);
        assert!(thumbs.load(folder, name, later).is_none());
        #[cfg(feature = "gallery")]
        {
            let size = |stamp| thumbs.original_size(folder, name, stamp);
            assert_eq!((size(now), size(later)), (Some((80, 40)), None));
        }
    }
}
