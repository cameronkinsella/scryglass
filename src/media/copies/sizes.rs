//! Reads image sizes from what was saved before and from file headers, so a
//! gallery can be laid out without decoding anything.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::{Stream, StreamExt, stream};
use tokio::sync::Semaphore;

use super::{Kind, Saved};
use crate::media::archive::ArchiveIndex;
use crate::media::dimensions;
use crate::media::pipeline::{Source, cache_key};
use crate::media::stamp::Stamp;

/// What is known of a file without decoding it. Anything unreadable is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Facts {
    pub size: Option<(u32, u32)>,
    /// How long a video is.
    pub duration: Option<Duration>,
}

/// Files read per turn in the thumbnail lane, so a long folder doesn't hold up
/// the pictures already in view.
const TURN: usize = 100;

/// The most files whose facts are sent together. Every group has the gallery
/// lay out the whole folder again.
const LARGEST_GROUP: usize = 50;

/// Sends facts in groups. Each is a quarter of all before it, so the first ones
/// arrive one by one and a gallery waits for few it doesn't need to open.
struct Groups {
    sender: UnboundedSender<Vec<(usize, Facts)>>,
    group: Vec<(usize, Facts)>,
    sent: usize,
}

impl Groups {
    /// Returns whether anyone still listens.
    fn add(&mut self, index: usize, facts: Facts) -> bool {
        self.group.push((index, facts));
        if self.group.len() >= (self.sent / 4).clamp(1, LARGEST_GROUP) {
            self.send();
        }
        !self.sender.is_closed()
    }

    fn send(&mut self) {
        let group = std::mem::take(&mut self.group);
        self.sent += group.len();
        let _ = self.sender.unbounded_send(group);
    }
}

/// What was saved along with a picture made from this version of a file.
fn saved_facts(source: &Source, path: &Path, stamp: Stamp, saved: &Saved) -> Option<Facts> {
    let (container, name) = cache_key(source, path);
    let copy = saved.copies.as_ref();
    if let Some((size, kind)) = copy.and_then(|copies| copies.facts(&container, &name, stamp)) {
        let duration = match kind {
            Kind::Video { duration } => duration,
            Kind::Still | Kind::Animation => None,
        };
        let size = Some(size);
        return Some(Facts { size, duration });
    }
    if crate::video::is_video(path) && matches!(source, Source::Fs) {
        // A thumbnail doesn't say how long it is.
        return None;
    }
    let thumbs = saved.thumbs.as_ref()?;
    let size = Some(thumbs.original_size(&container, &name, stamp)?);
    let duration = None;
    Some(Facts { size, duration })
}

/// One file's facts. It's opened only if nothing was saved. Blocking.
fn read_file(path: &Path, saved: &Saved) -> Facts {
    let stamp = saved.is_any().then(|| Stamp::of(path)).flatten();
    if let Some(facts) = stamp.and_then(|stamp| saved_facts(&Source::Fs, path, stamp, saved)) {
        return facts;
    }
    if crate::video::is_video(path) {
        let video = crate::video::probe(path);
        return Facts {
            size: video.map(|(size, _)| size),
            duration: video.and_then(|(_, duration)| duration),
        };
    }
    Facts {
        size: dimensions::of_file(path),
        duration: None,
    }
}

/// The size of an archive entry, unpacking no more of it than that takes.
fn entry_size(path: &Path, entry: &mut dyn Read) -> Option<(u32, u32)> {
    const FIRST_READ: u64 = 1 << 16;
    let mut start = Vec::new();
    loop {
        let more = FIRST_READ.max(start.len() as u64);
        let read = entry.take(more).read_to_end(&mut start).ok()?;
        let size = dimensions::of(path, &mut Cursor::new(&start));
        if size.is_some() || (read as u64) < more {
            return size;
        }
    }
}

/// Read `files` in `order`, one at a time, taking turns in `lane`. Dropping the
/// stream stops the reading.
pub fn read(
    source: Source,
    files: Arc<[PathBuf]>,
    order: Vec<usize>,
    lane: Arc<Semaphore>,
    saved: Saved,
) -> impl Stream<Item = Vec<(usize, Facts)>> {
    let (sender, receiver) = mpsc::unbounded();
    let mut groups = Groups {
        sender,
        group: Vec::new(),
        sent: 0,
    };
    let reading = async move {
        let turn = match source {
            Source::Fs => TURN,
            // Unpacked in one go.
            Source::Archive(_) => order.len().max(1),
        };
        for turn in order.chunks(turn) {
            let Ok(slot) = lane.clone().acquire_owned().await else {
                return;
            };
            let (turn, files) = (turn.to_vec(), files.clone());
            let (source, saved) = (source.clone(), saved.clone());
            let read = tokio::task::spawn_blocking(move || {
                let _slot = slot;
                crate::platform::run_below_normal(|| match &source {
                    Source::Fs => {
                        for index in turn {
                            if !groups.add(index, read_file(&files[index], &saved)) {
                                break;
                            }
                        }
                    }
                    Source::Archive(archive) => {
                        read_archive(&source, archive, &files, &turn, &saved, &mut groups);
                    }
                });
                groups
            });
            match read.await {
                Ok(back) if !back.sender.is_closed() => groups = back,
                _ => return,
            }
        }
        groups.send();
    };
    stream::select(
        receiver,
        stream::once(reading).filter_map(|()| std::future::ready(None)),
    )
}

/// Every entry gets reported: first those that needn't be unpacked, and the
/// unreadable ones last and without a size.
fn read_archive(
    source: &Source,
    archive: &ArchiveIndex,
    files: &[PathBuf],
    order: &[usize],
    saved: &Saved,
    groups: &mut Groups,
) {
    let now = Stamp::of(&archive.archive_path);
    let mut unpacked = Vec::new();
    let mut left = HashMap::new();
    for index in order {
        let path = files[*index].as_path();
        let known = now.and_then(|now| {
            let stamp = archive.entry_stamp(path, now);
            saved_facts(source, path, stamp, saved)
        });
        // FFmpeg needs a real file, so a video here stays unknown.
        if known.is_none() && !crate::video::is_video(path) {
            unpacked.push(path);
            left.insert(path, *index);
        } else if !groups.add(*index, known.unwrap_or_default()) {
            return;
        }
    }
    let _ = archive.walk(&unpacked, |path, entry| {
        left.remove(path).is_none_or(|index| {
            let size = entry_size(path, entry);
            let duration = None;
            groups.add(index, Facts { size, duration })
        })
    });
    for index in left.into_values() {
        if !groups.add(index, Facts::default()) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(width, height)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn an_unreadable_file_has_no_size() {
        let dir = TempDir::new().unwrap();
        let broken = dir.path().join("broken.png");
        std::fs::write(&broken, b"nope").unwrap();
        assert_eq!(read_file(&broken, &Saved::default()), Facts::default());
        let missing = read_file(&dir.path().join("missing.png"), &Saved::default());
        assert_eq!(missing, Facts::default());
    }

    async fn read_all(source: Source, files: Arc<[PathBuf]>, center: usize) -> Vec<(usize, Facts)> {
        read_groups(source, files, center, Saved::default())
            .await
            .concat()
    }

    async fn read_groups(
        source: Source,
        files: Arc<[PathBuf]>,
        center: usize,
        saved: Saved,
    ) -> Vec<Vec<(usize, Facts)>> {
        let lane = Arc::new(Semaphore::new(1));
        let order = crate::nav::outward(center, 0..files.len()).collect();
        read(source, files, order, lane, saved).collect().await
    }

    /// Overwrite a file with as many zeros, keeping its date.
    #[cfg(feature = "disk-thumbs")]
    fn ruin(path: &Path) {
        let meta = std::fs::metadata(path).unwrap();
        std::fs::write(path, vec![0; meta.len() as usize]).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(meta.modified().unwrap()).unwrap();
    }

    /// Save a picture for `path`, as if it had been on screen before.
    #[cfg(feature = "disk-thumbs")]
    fn save(saved: &Saved, source: &Source, path: &Path, original: (u32, u32), kind: Kind) {
        let (container, name) = cache_key(source, path);
        let picture = super::super::Picture {
            handle: iced::widget::image::Handle::from_rgba(1, 1, vec![0; 4]),
            size: (1, 1),
            original,
            quality: super::super::Quality::Sharp,
            kind,
        };
        let copies = saved.copies.as_ref().unwrap();
        assert!(copies.store(&container, &name, source.stamp(path).unwrap(), &picture));
    }

    #[cfg(feature = "disk-thumbs")]
    fn saved_in(dir: &TempDir) -> Saved {
        use crate::media::copies::disk::DiskCopies;
        use crate::media::disk_thumbs::DiskThumbs;
        Saved {
            copies: Some(DiskCopies::at(dir.path().join("gallery"), u64::MAX)),
            thumbs: Some(DiskThumbs::at(dir.path().join("thumbs"))),
        }
    }

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn a_second_visit_opens_neither_photos_nor_archives() {
        let dir = TempDir::new().unwrap();
        let saved = saved_in(&dir);
        let photo = dir.path().join("photo.png");
        std::fs::write(&photo, png(30, 20)).unwrap();
        let archive = crate::app::test_support::archive_source(&dir, &["1.png", "2.png"]);
        let Source::Archive(index) = &archive else {
            panic!("expected an archive");
        };
        let entries = index.image_entries();
        let ruined = index.archive_path.clone();
        for (source, files, ruined) in [
            (Source::Fs, vec![photo.clone()], photo),
            (archive.clone(), entries, ruined),
        ] {
            let sizes = async || {
                let read = read_groups(source.clone(), files.clone().into(), 0, saved.clone());
                read.await.concat()
            };
            let first = sizes().await;
            assert!(first.iter().all(|(_, facts)| facts.size.is_some()));
            for (index, facts) in &first {
                let size = facts.size.unwrap();
                save(&saved, &source, &files[*index], size, Kind::Still);
            }
            ruin(&ruined);
            assert_eq!(sizes().await, first);
        }
    }

    #[tokio::test]
    async fn sizes_come_in_groups_and_the_first_ones_singly() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, png(3, 2)).unwrap();
        let files: Arc<[PathBuf]> = vec![path; 1003].into();
        let groups = read_groups(Source::Fs, files, 500, Saved::default()).await;
        assert_eq!(groups.concat().len(), 1003);
        let mut before = 0;
        for group in &groups {
            let largest = (before / 4).clamp(1, LARGEST_GROUP);
            assert!((1..=largest).contains(&group.len()), "{before}");
            before += group.len();
        }
        assert!(groups.len() < 50, "{}", groups.len());
    }

    #[test]
    fn nothing_more_is_read_once_nobody_listens() {
        let (sender, receiver) = mpsc::unbounded();
        let mut groups = Groups {
            sender,
            group: Vec::new(),
            sent: 1000,
        };
        assert!(groups.add(0, Facts::default()));
        drop(receiver);
        assert!(!groups.add(1, Facts::default()));
    }

    #[tokio::test]
    async fn an_archive_reports_every_entry() {
        use std::io::Write;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            ("1.png", png(1, 1)),
            ("2.png", b"nope".to_vec()),
            ("3.png", png(300, 200)),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        let archive = ArchiveIndex::open(&path).unwrap();
        let files: Arc<[PathBuf]> = archive.image_entries().into();
        let archive = Source::Archive(Arc::new(archive));
        let read = read_all(archive.clone(), files.clone(), 2).await;
        let sizes: Vec<_> = read
            .iter()
            .map(|(index, facts)| (*index, facts.size))
            .collect();
        assert_eq!(sizes, [(2, Some((300, 200))), (1, None), (0, Some((1, 1)))]);

        std::fs::remove_file(&path).unwrap();
        let mut read = read_all(archive, files, 2).await;
        read.sort_unstable_by_key(|(index, _)| *index);
        assert_eq!(read, [0, 1, 2].map(|index| (index, Facts::default())));
    }

    #[test]
    fn an_entry_is_unpacked_only_as_far_as_its_header() {
        let mut long = png(20, 10);
        long.resize(1 << 20, 0);
        let mut entry = Cursor::new(long);
        assert_eq!(entry_size(Path::new("a.png"), &mut entry), Some((20, 10)));
        assert_eq!(entry.position(), 1 << 16);
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn a_saved_thumbnail_gives_the_size_its_format_hides() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.nef");
        std::fs::write(&path, b"raw").unwrap();
        let saved = saved_in(&dir);
        assert_eq!(read_file(&path, &saved).size, None);
        let thumb = crate::media::ThumbData {
            width: 3,
            height: 2,
            pixels: vec![0; 24],
            original_size: (6000, 4000),
        };
        let (container, name) = cache_key(&Source::Fs, &path);
        let thumbs = saved.thumbs.as_ref().unwrap();
        thumbs.store(&container, &name, Stamp::of(&path).unwrap(), &thumb);
        assert_eq!(read_file(&path, &saved).size, Some((6000, 4000)));
    }

    #[cfg(all(feature = "video", feature = "disk-thumbs"))]
    #[test]
    fn a_video_with_a_copy_is_not_opened_until_it_changes() {
        let dir = TempDir::new().unwrap();
        // FFmpeg can't read this one, so what is known comes from the copy.
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, b"nope").unwrap();
        let saved = saved_in(&dir);
        let facts = Facts {
            size: Some((1920, 1080)),
            duration: Some(Duration::from_secs(75)),
        };
        let duration = facts.duration;
        let kind = Kind::Video { duration };
        save(&saved, &Source::Fs, &path, (1920, 1080), kind);
        assert_eq!(read_file(&path, &saved), facts);
        std::fs::write(&path, b"changed").unwrap();
        assert_eq!(read_file(&path, &saved), Facts::default());
    }

    #[tokio::test]
    async fn the_whole_folder_is_read_from_the_center_out() {
        let dir = TempDir::new().unwrap();
        let files: Arc<[PathBuf]> = (1..=5)
            .map(|size| {
                let path = dir.path().join(format!("{size}.png"));
                std::fs::write(&path, png(size, 1)).unwrap();
                path
            })
            .collect();
        let read = read_all(Source::Fs, files, 1).await;
        let sizes: Vec<_> = read
            .iter()
            .map(|(index, facts)| (*index, facts.size.unwrap().0))
            .collect();
        assert_eq!(sizes, [(1, 2), (2, 3), (0, 1), (3, 4), (4, 5)]);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn an_svg_reports_the_size_it_is_drawn_at() {
        use crate::media::DecodedMedia;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.svg");
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"/>"#;
        std::fs::write(&path, svg).unwrap();
        let format = crate::media::registry::global().find(&path, svg).unwrap();
        let DecodedMedia::Static(decoded) = format.decode(svg, &Default::default()).unwrap() else {
            panic!("expected a still");
        };
        let facts = read_file(&path, &Saved::default());
        assert_eq!(facts.size, Some(decoded.original_size));
    }

    #[cfg(feature = "jxl")]
    #[test]
    fn a_jxl_reports_its_size_from_the_header() {
        use zune_core::bit_depth::BitDepth;
        use zune_core::colorspace::ColorSpace;
        use zune_core::options::EncoderOptions;
        let options = EncoderOptions::new(30, 20, ColorSpace::RGB, BitDepth::Eight);
        let pixels = vec![9; 30 * 20 * 3];
        let mut bytes = Vec::new();
        zune_jpegxl::JxlSimpleEncoder::new(&pixels, options)
            .encode(&mut bytes)
            .unwrap();
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.jxl");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read_file(&path, &Saved::default()).size, Some((30, 20)));
    }
}
