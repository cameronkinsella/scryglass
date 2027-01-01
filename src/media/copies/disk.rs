//! Gallery copies in a [`DiskStore`], beside the filmstrip's thumbnails.
//!
//! Data of an entry: the original's size, the kind of file (u8), a video's
//! length in microseconds (u64 little endian, zero when the file doesn't tell),
//! then the pixels as QOI. Everything here blocks, so run it on a worker.

use std::ffi::OsStr;
use std::ops::Deref;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::Duration;

use iced::widget::image::Handle;

use super::{Kind, Picture, Quality};
use crate::media::disk_store::{self, DiskStore, Format, SharedIndex};
use crate::media::disk_thumbs;
use crate::media::stamp::Stamp;

const FORMAT: Format = Format {
    extension: "sgg",
    mark: *b"SGG4",
};

/// Before the pixels.
const HEADER: usize = 17;

/// The saved copies. Clones share one limit.
#[derive(Debug, Clone)]
pub struct DiskCopies(DiskStore);

impl Deref for DiskCopies {
    type Target = DiskStore;

    fn deref(&self) -> &DiskStore {
        &self.0
    }
}

impl DiskCopies {
    /// The store in its usual place, or `None` without a cache folder. Creates
    /// nothing until a copy is saved. All of them share one index.
    pub fn new(limit: u64) -> Option<Self> {
        static INDEX: LazyLock<SharedIndex> = LazyLock::new(SharedIndex::default);
        let store = DiskStore::new(root()?, FORMAT, limit, INDEX.clone());
        Some(Self(store))
    }

    #[cfg(test)]
    pub fn at(root: PathBuf, limit: u64) -> Self {
        Self(DiskStore::new(root, FORMAT, limit, Arc::default()))
    }

    /// The copy of this version of a file.
    pub fn load(&self, container: &Path, name: &OsStr, stamp: Stamp) -> Option<Picture> {
        self.0.load(container, name, stamp, decode)
    }

    /// The original's size and kind, without reading the pixels.
    pub fn facts(
        &self,
        container: &Path,
        name: &OsStr,
        stamp: Stamp,
    ) -> Option<((u32, u32), Kind)> {
        read_header(&self.peek(container, name, stamp)?)
    }

    /// Save a copy, unless it alone is over the limit. Returns whether it was
    /// saved.
    pub fn store(&self, container: &Path, name: &OsStr, stamp: Stamp, picture: &Picture) -> bool {
        encode(picture).is_some_and(|data| self.0.store(container, name, stamp, &data))
    }
}

fn root() -> Option<PathBuf> {
    Some(disk_thumbs::store_root()?.with_file_name("gallery"))
}

/// What the saved copies take on disk, whether or not the gallery is on.
pub fn size_on_disk() -> u64 {
    root().map_or(0, |root| disk_store::size_of(&root))
}

fn encode(picture: &Picture) -> Option<Vec<u8>> {
    let Handle::Rgba { pixels, .. } = &picture.handle else {
        return None;
    };
    let (kind, duration) = match picture.kind {
        Kind::Still => (0, None),
        Kind::Animation => (1, None),
        Kind::Video { duration } => (2, duration),
    };
    let micros = duration.map_or(0, |duration| duration.as_micros() as u64);
    let mut data = disk_store::size_to_bytes(picture.original).to_vec();
    data.push(kind);
    data.extend_from_slice(&micros.to_le_bytes());
    disk_store::write_pixels(&mut data, picture.size, pixels)?;
    Some(data)
}

fn read_header(header: &[u8; HEADER]) -> Option<((u32, u32), Kind)> {
    let (size, [kind, micros @ ..]) = header.split_first_chunk()? else {
        return None;
    };
    let micros = u64::from_le_bytes(micros.try_into().ok()?);
    let kind = match kind {
        0 => Kind::Still,
        1 => Kind::Animation,
        2 => Kind::Video {
            duration: (micros > 0).then(|| Duration::from_micros(micros)),
        },
        _ => return None,
    };
    Some((disk_store::size_from_bytes(*size), kind))
}

fn decode(data: &[u8]) -> Option<Picture> {
    let (header, qoi) = data.split_first_chunk()?;
    let (original, kind) = read_header(header)?;
    let (size, pixels) = disk_store::read_pixels(qoi)?;
    Some(Picture {
        handle: Handle::from_rgba(size.0, size.1, pixels),
        size,
        original,
        quality: Quality::Sharp,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn a_copy_comes_back_as_it_was_saved() {
        let dir = TempDir::new().unwrap();
        let copies = DiskCopies::at(dir.path().join("gallery"), u64::MAX);
        let (folder, name) = (Path::new("photos"), OsStr::new("a"));
        let (now, later) = (Stamp::new(1, 1), Stamp::new(2, 1));
        let pixels: Vec<u8> = (0..6 * 4 * 4).collect();
        let videos = [None, Some(Duration::from_millis(1500))];
        let videos = videos.map(|duration| Kind::Video { duration });
        for kind in [Kind::Still, Kind::Animation, videos[0], videos[1]] {
            let saved = Picture {
                handle: Handle::from_rgba(6, 4, pixels.clone()),
                size: (6, 4),
                original: (600, 400),
                quality: Quality::Sharp,
                kind,
            };
            assert!(copies.store(folder, name, now, &saved));
            let loaded = copies.load(folder, name, now).unwrap();
            let Handle::Rgba { pixels: found, .. } = &loaded.handle else {
                panic!("expected pixels");
            };
            assert_eq!(found[..], pixels);
            assert_eq!(
                (loaded.size, loaded.original, loaded.quality, loaded.kind),
                (saved.size, saved.original, saved.quality, kind)
            );
            let facts = |stamp| copies.facts(folder, name, stamp);
            assert_eq!(facts(now), Some((saved.original, kind)));
            assert_eq!(facts(later), None);
        }
    }
}
