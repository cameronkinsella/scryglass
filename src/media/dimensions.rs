//! The size of an image as decoding it would report it, read without decoding
//! its pixels. Blocking, so run it on a worker.

use std::io::Read;
use std::path::Path;

use super::pipeline::Source;
use super::registry::{self, ReadSeek};

/// The size of an image file, or `None` when its format only gives one after a
/// decode.
pub fn of_file(path: &Path) -> Option<(u32, u32)> {
    let (mut file, _) = Source::Fs.open(path).ok()?;
    let avif = || {
        let extension = path.extension()?;
        // FFmpeg reads these, which needs the file itself.
        let probed = extension.eq_ignore_ascii_case("avif");
        probed.then(|| crate::video::probe(path))?
    };
    of(path, &mut *file).or_else(|| Some(avif()?.0))
}

/// Like [`of_file`], from an opened file or the start of one.
pub fn of(path: &Path, file: &mut dyn ReadSeek) -> Option<(u32, u32)> {
    let mut magic = Vec::new();
    file.take(16).read_to_end(&mut magic).ok()?;
    file.rewind().ok()?;
    registry::global()
        .find(path, &magic)?
        .dimensions(file)
        .filter(|(width, height)| *width > 0 && *height > 0)
}
