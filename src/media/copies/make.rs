//! Makes gallery copies: a quick preview where one exists, then a sharp copy.
//! Everything here blocks, so run it on a worker.

use std::ffi::OsString;
use std::path::PathBuf;

use iced::widget::image::Handle;

use super::disk::DiskCopies;
use super::play::is_animated;
use super::{Kind, Picture, Quality, Saved};
use crate::media::pipeline::{Source, cache_key};
use crate::media::registry::{self, DecodeIntent, DecodeOpts};
use crate::media::stamp::Stamp;
use crate::media::store::RamImage;
use crate::media::{DecodedMedia, MediaError, ThumbData, regime, thumbs};

/// The file a copy is made of.
#[derive(Debug, Clone)]
pub struct Subject {
    pub source: Source,
    pub path: PathBuf,
    /// The image itself, when it is loaded already.
    pub loaded: Option<RamImage>,
}

impl Subject {
    fn key(&self) -> (PathBuf, OsString) {
        cache_key(&self.source, &self.path)
    }

    fn is_video(&self) -> bool {
        crate::video::is_video(&self.path)
    }
}

/// Something to show without decoding the whole file: the saved copy, else a
/// thumbnail. Saves nothing.
pub fn preview(subject: &Subject, saved: &Saved) -> Option<Picture> {
    let (container, name) = subject.key();
    let stamp = saved.is_any().then(|| subject.source.stamp(&subject.path));
    let stamp = stamp.flatten();
    let copy = |copies: &DiskCopies| copies.load(&container, &name, stamp?);
    if let Some(picture) = saved.copies.as_ref().and_then(copy) {
        return Some(picture);
    }
    let thumb = saved
        .thumbs
        .as_ref()
        .and_then(|thumbs| thumbs.load(&container, &name, stamp?))
        .or_else(|| embedded_thumb(subject))?;
    let ThumbData {
        width,
        height,
        pixels,
        original_size,
    } = thumb;
    Some(Picture {
        handle: Handle::from_rgba(width, height, pixels),
        size: (width, height),
        original: original_size,
        quality: Quality::Preview,
        kind: Kind::Still,
    })
}

/// The preview in a photo's EXIF data. Getting at one in an archive means
/// unpacking the photo, which the sharp copy then does again.
fn embedded_thumb(subject: &Subject) -> Option<ThumbData> {
    use std::io::Read;
    if subject.is_video() || !matches!(subject.source, Source::Fs) {
        return None;
    }
    let (file, _) = subject.source.open(&subject.path).ok()?;
    let mut prefix = Vec::new();
    file.take(thumbs::PREFIX_LEN as u64)
        .read_to_end(&mut prefix)
        .ok()?;
    thumbs::thumb_from_prefix(&prefix)
}

/// How a sharp copy is made.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    /// Height of the copy in pixels.
    pub height: u32,
    /// Height of the copy saved to disk, or `None` to save nothing.
    pub saved_height: Option<u32>,
    /// The pixels a saved copy has to cover to be taken instead, or `None` to
    /// make a new one regardless.
    pub good_enough: Option<(u32, u32)>,
}

/// Decode the file and shrink it to the target height, unless a saved copy will
/// do. Only what was made from the file itself is saved, since an image loaded
/// earlier may be of another version.
///
/// # Errors
/// When the file can't be read or decoded, and for a video in an archive.
pub fn sharp(
    subject: &Subject,
    target: Target,
    opts: &DecodeOpts,
    copies: Option<&DiskCopies>,
) -> Result<Picture, MediaError> {
    let (container, name) = subject.key();
    if let (Some(copies), Some(wanted)) = (copies, target.good_enough)
        && let Some(stamp) = subject.source.stamp(&subject.path)
        && let Some(saved) = copies.load(&container, &name, stamp)
        && saved.covers(wanted)
    {
        return Ok(saved);
    }
    if let Some(image) = &subject.loaded
        && let Handle::Rgba { width, height, .. } = image.handle
    {
        let whole = Picture {
            handle: image.handle.clone(),
            size: (width, height),
            original: image.original_size,
            quality: Quality::Sharp,
            kind: Kind::Still,
        };
        return Ok(shrunk(&whole, target.height, opts));
    }
    let (picture, stamp) = if subject.is_video() {
        first_frame(subject, target.height, opts)?
    } else {
        decode(subject, target.height, opts)?
    };
    if let (Some(copies), Some(stamp), Some(height)) = (copies, stamp, target.saved_height) {
        copies.store(&container, &name, stamp, &shrunk(&picture, height, opts));
    }
    Ok(picture)
}

/// A copy, and the version of the file it was made from.
type Made = (Picture, Option<Stamp>);

fn decode(subject: &Subject, height: u32, opts: &DecodeOpts) -> Result<Made, MediaError> {
    let (bytes, stamp) = subject.source.read(&subject.path)?;
    let format = registry::global()
        .find(&subject.path, &bytes[..bytes.len().min(16)])
        .ok_or(MediaError::Unsupported)?;
    let opts = DecodeOpts {
        intent: DecodeIntent::Gallery { height },
        ..*opts
    };
    let DecodedMedia::Static(image) = format.decode(&bytes, &opts)? else {
        return Err(MediaError::Unsupported);
    };
    let picture = Picture {
        handle: Handle::from_rgba(image.width, image.height, image.pixels),
        size: (image.width, image.height),
        original: image.original_size,
        quality: Quality::Sharp,
        kind: if is_animated(&bytes) {
            Kind::Animation
        } else {
            Kind::Still
        },
    };
    Ok((picture, stamp))
}

#[cfg(feature = "video")]
fn first_frame(subject: &Subject, height: u32, opts: &DecodeOpts) -> Result<Made, MediaError> {
    if !matches!(subject.source, Source::Fs) {
        return Err(MediaError::Unsupported);
    }
    // Taken first, so a file that changes meanwhile won't match its copy.
    let stamp = Stamp::of(&subject.path);
    let fit = |size| regime::fit_height(size, height, opts.max_dimension);
    let frame = crate::video::first_frame(&subject.path, fit)?;
    let picture = Picture {
        handle: Handle::from_rgba(frame.width, frame.height, frame.pixels),
        size: (frame.width, frame.height),
        original: frame.native_size,
        quality: Quality::Sharp,
        kind: Kind::Video {
            duration: frame.duration,
        },
    };
    Ok((picture, stamp))
}

#[cfg(not(feature = "video"))]
fn first_frame(_: &Subject, _: u32, _: &DecodeOpts) -> Result<Made, MediaError> {
    Err(MediaError::Unsupported)
}

/// `picture` at the given height, or less if it would be too wide for a texture.
fn shrunk(picture: &Picture, height: u32, opts: &DecodeOpts) -> Picture {
    let size = regime::fit_height(picture.size, height, opts.max_dimension);
    let resized = size.and_then(|size| {
        let Handle::Rgba { pixels, .. } = &picture.handle else {
            return None;
        };
        let (width, height) = picture.size;
        let view = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, &pixels[..])?;
        let filter = image::imageops::FilterType::CatmullRom;
        let small = image::imageops::resize(&view, size.0, size.1, filter);
        Some((size, small.into_raw()))
    });
    match resized {
        Some((size, pixels)) => Picture {
            handle: Handle::from_rgba(size.0, size.1, pixels),
            size,
            ..picture.clone()
        },
        None => picture.clone(),
    }
}

#[cfg(all(test, feature = "disk-thumbs"))]
mod tests {
    use super::*;
    use crate::media::disk_thumbs::DiskThumbs;
    use tempfile::TempDir;

    struct Fixture {
        dir: TempDir,
        copies: DiskCopies,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let copies = DiskCopies::at(dir.path().join("gallery"), u64::MAX);
            Self { dir, copies }
        }

        fn file(&self, name: &str, bytes: &[u8]) -> Subject {
            let path = self.dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            Subject {
                source: Source::Fs,
                path,
                loaded: None,
            }
        }

        fn preview(&self, subject: &Subject) -> Option<Picture> {
            preview(subject, &self.saved())
        }

        fn saved(&self) -> Saved {
            Saved {
                copies: Some(self.copies.clone()),
                thumbs: None,
            }
        }

        fn sharp(
            &self,
            subject: &Subject,
            height: u32,
            saved_height: Option<u32>,
        ) -> Result<Picture, MediaError> {
            let target = Target {
                height,
                saved_height,
                good_enough: None,
            };
            sharp(subject, target, &DecodeOpts::default(), Some(&self.copies))
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(width, height)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_saved_copy_replaces_the_next_decode() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        assert!(f.preview(&subject).is_none());
        let made = f.sharp(&subject, 20, Some(20)).unwrap();
        assert_eq!((made.size, made.original), ((40, 20), (80, 40)));
        assert_eq!((made.quality, made.kind), (Quality::Sharp, Kind::Still));
        let saved = f.preview(&subject).unwrap();
        assert_eq!((saved.size, saved.original), (made.size, made.original));
        assert_eq!(saved.quality, Quality::Sharp);
    }

    #[test]
    fn a_taller_copy_is_saved_at_the_usual_height() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        assert_eq!(f.sharp(&subject, 30, Some(20)).unwrap().size, (60, 30));
        assert_eq!(f.preview(&subject).unwrap().size, (40, 20));
    }

    /// An image as the viewer has it loaded.
    fn loaded(width: u32, height: u32) -> Option<RamImage> {
        let pixels = vec![7; (width * height * 4) as usize];
        Some(RamImage {
            handle: Handle::from_rgba(width, height, pixels),
            original_size: (width, height),
            decode_time: None,
        })
    }

    #[test]
    fn a_loaded_image_is_shrunk_without_reading_the_file_or_saving() {
        let f = Fixture::new();
        let mut subject = f.file("a.png", b"not decodable");
        subject.loaded = loaded(80, 40);
        let made = f.sharp(&subject, 20, Some(20)).unwrap();
        assert_eq!((made.size, made.original), ((40, 20), (80, 40)));
        // It may have been loaded before the file changed.
        assert!(f.preview(&subject).is_none());
    }

    #[test]
    fn a_panorama_is_never_wider_than_a_texture() {
        let f = Fixture::new();
        let opts = DecodeOpts::default();
        let widest = opts.max_dimension;
        let mut subject = f.file("a.png", &png(widest + 1000, 20));
        assert_eq!(f.sharp(&subject, 20, None).unwrap().size.0, widest);
        subject.loaded = loaded(widest + 1000, 20);
        assert_eq!(f.sharp(&subject, 20, None).unwrap().size.0, widest);
    }

    #[test]
    fn a_new_tile_in_an_archive_reads_its_entry_once() {
        let f = Fixture::new();
        let path = f.dir.path().join("a.zip");
        let photo = crate::media::thumbs::tests::photo_with_preview();
        let archive = crate::app::test_support::archive_of(&path, &[("a.jpg", &photo)]);
        let mut subject = f.file("a.jpg", &photo);
        assert!(f.preview(&subject).is_some(), "a file's own preview");
        subject.source = archive;
        subject.path = "a.jpg".into();
        // Only the sharp copy unpacks it.
        assert!(f.preview(&subject).is_none());
        assert!(f.sharp(&subject, 20, None).is_ok());
    }

    #[test]
    fn a_saved_copy_is_used_if_it_covers_the_tile() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        f.sharp(&subject, 20, Some(20)).unwrap();
        let sharp = |good_enough| {
            let target = Target {
                height: 30,
                saved_height: None,
                good_enough: Some(good_enough),
            };
            let opts = DecodeOpts::default();
            super::sharp(&subject, target, &opts, Some(&f.copies)).unwrap()
        };
        assert_eq!(sharp((40, 20)).size, (40, 20));
        assert_eq!(sharp((60, 30)).size, (60, 30));
    }

    #[test]
    fn a_small_image_keeps_its_size() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(8, 4));
        assert_eq!(f.sharp(&subject, 20, Some(20)).unwrap().size, (8, 4));
    }

    #[test]
    fn nothing_is_saved_unless_asked() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        f.sharp(&subject, 20, None).unwrap();
        assert!(f.preview(&subject).is_none());
        assert!(preview(&subject, &Saved::default()).is_none());
    }

    #[test]
    fn an_edited_file_is_made_again() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        f.sharp(&subject, 20, Some(20)).unwrap();
        f.file("a.png", &png(90, 45));
        assert!(f.preview(&subject).is_none());
    }

    #[test]
    fn an_animation_is_recognized_and_keeps_its_first_frame() {
        let f = Fixture::new();
        let subject = f.file("a.gif", &crate::media::copies::play::tests::gif(3));
        let made = f.sharp(&subject, 20, Some(20)).unwrap();
        assert_eq!((made.size, made.kind), ((2, 1), Kind::Animation));
        assert_eq!(f.preview(&subject).unwrap().kind, Kind::Animation);
    }

    #[test]
    fn an_undecodable_file_is_an_error() {
        let f = Fixture::new();
        let subject = f.file("a.png", b"nope");
        assert!(f.sharp(&subject, 20, Some(20)).is_err());
        assert!(f.preview(&subject).is_none());
        std::fs::remove_file(&subject.path).unwrap();
        assert!(f.sharp(&subject, 20, Some(20)).is_err());
    }

    #[test]
    fn a_filmstrip_thumbnail_stands_in() {
        let f = Fixture::new();
        let subject = f.file("a.png", &png(80, 40));
        let thumbs = DiskThumbs::at(f.dir.path().join("thumbs"));
        let thumb = ThumbData {
            width: 8,
            height: 4,
            pixels: vec![0; 8 * 4 * 4],
            original_size: (80, 40),
        };
        let (container, name) = subject.key();
        let stamp = Stamp::of(&subject.path).unwrap();
        thumbs.store(&container, &name, stamp, &thumb);
        let saved = Saved {
            thumbs: Some(thumbs),
            ..f.saved()
        };
        let shown = preview(&subject, &saved).unwrap();
        assert_eq!(shown.quality, Quality::Preview);
        assert_eq!((shown.size, shown.original), ((8, 4), (80, 40)));
    }
}
