//! What each window's gallery holds, and what they all share.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Instant;

use iced::task;

use super::layout::{Shape, Sizes};
use super::widget::{Badge, Visible, opening_view};
use crate::config::GalleryConfig;
use crate::media::copies::disk::DiskCopies;
use crate::media::copies::make::Target;
use crate::media::copies::sizes::Facts;
use crate::media::copies::{Claimant, Copies, Kind, Picture, Quality};
use crate::media::pipeline::{Source, thumb_key};
use crate::ui::image_surface::Keepalive;
#[cfg(feature = "video")]
use crate::video::VideoFrame;

/// Names a file list a gallery showed, which the indices in a message go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List {
    gallery: u64,
    revision: u64,
}

/// Shared by every window's gallery. Empty until one is opened.
#[derive(Default)]
pub struct Store {
    pub copies: Copies,
    disk: Option<DiskCopies>,
    /// Images being loaded. A job and then its result hold the other end, so one
    /// that is dropped frees its image for another gallery.
    making: HashMap<PathBuf, Weak<()>>,
}

impl Store {
    /// Take on the settings, which by itself creates no files. Nothing is saved to
    /// disk without the disk thumbnails setting.
    pub fn adopt(&mut self, config: &GalleryConfig, saves: bool) {
        self.copies.set_limit(config.memory_limit.0);
        let limit = config.disk_limit.0;
        match &self.disk {
            Some(disk) if saves && limit > 0 => disk.set_limit(limit),
            None if saves && limit > 0 => self.disk = DiskCopies::new(limit),
            _ => self.disk = None,
        }
    }

    pub fn disk(&self) -> Option<&DiskCopies> {
        self.disk.as_ref()
    }

    /// Save copies under `root` from now on.
    #[cfg(all(test, feature = "disk-thumbs"))]
    pub fn save_at(&mut self, root: PathBuf) {
        self.disk = Some(DiskCopies::at(root, u64::MAX));
    }

    fn is_making(&self, key: &Path) -> bool {
        self.making
            .get(key)
            .is_some_and(|token| token.strong_count() > 0)
    }

    /// Mark an image as being loaded until the returned token is dropped.
    pub fn start_making(&mut self, key: PathBuf) -> Arc<()> {
        self.making.retain(|_, token| token.strong_count() > 0);
        let token = Arc::new(());
        self.making.insert(key, Arc::downgrade(&token));
        token
    }

    /// The image is loaded. `false` if it was taken over since, which makes the
    /// result one of an older version.
    pub fn end_making(&mut self, key: &Path, token: &Arc<()>) -> bool {
        let is_ours = |held: &Weak<()>| std::ptr::eq(held.as_ptr(), Arc::as_ptr(token));
        let ours = self.making.get(key).is_some_and(is_ours);
        if ours {
            self.making.remove(key);
        }
        ours
    }

    /// Changed files need new copies, and what is being made of them is too old.
    /// Nothing is made of them until the returned token is dropped.
    pub fn hold_back(&mut self, keys: impl Iterator<Item = PathBuf>) -> Arc<()> {
        let token = Arc::new(());
        for key in keys {
            self.copies.mark_outdated(&key);
            self.making.insert(key, Arc::downgrade(&token));
        }
        token
    }
}

/// Loading an image takes one of these at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A saved copy or thumbnail, without decoding the image.
    Preview,
    Sharp,
}

/// A photo that is playing under the pointer.
pub struct Playing {
    pub index: usize,
    pub frame: Option<Frame>,
    /// Dropping it stops the playback.
    pub _stream: task::Handle,
}

/// One frame of whatever is playing.
#[derive(Clone)]
pub enum Frame {
    Image(Keepalive),
    /// With the id its textures go by.
    #[cfg(feature = "video")]
    Video(u64, Arc<VideoFrame>),
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Frame::Image(_) => "Image",
            #[cfg(feature = "video")]
            Frame::Video(..) => "Video",
        })
    }
}

/// What is known of a file.
#[derive(Clone, Copy, Default)]
struct Known {
    facts: Facts,
    /// Whether all there is to read was read. A picture of a photo only gives a
    /// size.
    read: bool,
}

/// One window's gallery. Outlives being closed for a while, so opening it again
/// is quick.
pub struct Gallery {
    /// Names this gallery in its messages, since the viewer it belongs to can be
    /// replaced while they are on their way.
    pub id: u64,
    pub open: bool,
    /// Whether enough sizes are known to show it.
    pub shown: bool,
    pub opened_at: Instant,
    pub open_at: usize,
    pub files: Arc<[PathBuf]>,
    pub revision: u64,
    known: Vec<Known>,
    pub sizes: Sizes,
    badges: HashMap<usize, Badge>,
    pub claimant: Claimant,
    pub visible: Vec<Visible>,
    pub scale: f32,
    /// Slots asked for and not yet given.
    pub slots: usize,
    /// Jobs running in a slot.
    pub jobs: usize,
    /// Whether it is still loading what is in view.
    pub loading: bool,
    /// Files a preview was looked for.
    pub previewed: HashSet<PathBuf>,
    /// How tall a sharp copy was asked for.
    pub sharpened: HashMap<PathBuf, u32>,
    pub failed: HashSet<PathBuf>,
    /// Changed files that may still be written to. Their pictures stay as they are
    /// until the folder goes quiet.
    pub writing: HashSet<PathBuf>,
    /// Files whose texture is being made.
    pub fitting: HashSet<PathBuf>,
    /// The photo the pointer rests on.
    pub hovered: Option<usize>,
    /// Counts the photos the pointer has rested on.
    pub hover: u64,
    pub playing: Option<Playing>,
    /// Dropping it stops the size reading.
    pub reading: Option<task::Handle>,
    /// Counts the times the sizes were asked for, to tell a late answer.
    pub readings: u64,
    pub resume_video: bool,
    /// Counts the times it was opened and closed.
    pub changes: u64,
}

impl Gallery {
    pub fn new(files: Arc<[PathBuf]>, revision: u64, claimant: Claimant) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let count = files.len();
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            open: false,
            shown: false,
            opened_at: Instant::now(),
            open_at: 0,
            files,
            revision,
            known: vec![Known::default(); count],
            sizes: vec![None; count].into(),
            badges: HashMap::new(),
            claimant,
            visible: Vec::new(),
            scale: 1.0,
            slots: 0,
            jobs: 0,
            loading: false,
            previewed: HashSet::new(),
            sharpened: HashMap::new(),
            failed: HashSet::new(),
            writing: HashSet::new(),
            fitting: HashSet::new(),
            hovered: None,
            hover: 0,
            playing: None,
            reading: None,
            readings: 0,
            resume_video: false,
            changes: 0,
        }
    }

    pub fn list(&self) -> List {
        List {
            gallery: self.id,
            revision: self.revision,
        }
    }

    pub fn stop_reading(&mut self) {
        self.reading = None;
        self.readings += 1;
    }

    /// Forget what was read of files that changed, and of every file if `all` may
    /// have. Their old size holds their place until the new one is read.
    pub fn forget(&mut self, paths: &HashSet<PathBuf>, all: bool) {
        self.stop_reading();
        // One of them may get into the list only now.
        self.writing.retain(|path| !all && !paths.contains(path));
        for (index, path) in self.files.iter().enumerate() {
            let changed = paths.contains(path);
            if !changed && !all {
                continue;
            }
            self.known[index].read = false;
            if !changed {
                continue;
            }
            self.badges.remove(&index);
            self.previewed.remove(path);
            self.sharpened.remove(path);
            self.failed.remove(path);
            if self.playing.as_ref().is_some_and(|p| p.index == index) {
                // The pointer still rests there, so the new version plays next.
                self.hover += 1;
                self.playing = None;
            }
        }
    }

    /// Take on a changed file list, keeping what is known of files still in it.
    pub fn follow(&mut self, files: Arc<[PathBuf]>, revision: u64) {
        let known = self.known.iter().copied();
        let known: HashMap<_, _> = self.files.iter().zip(known).collect();
        let known = files.iter().map(|path| known.get(path).copied());
        self.known = known.map(Option::unwrap_or_default).collect();
        self.files = files;
        self.revision = revision;
        // These go by the old numbers. The widget reports the new ones.
        self.badges.clear();
        self.visible.clear();
        self.stop_hover();
        self.update_sizes();
    }

    pub fn stop_hover(&mut self) {
        self.hover += 1;
        self.hovered = None;
        self.playing = None;
    }

    /// Keep what is known of a file under its new name.
    pub fn rename(&mut self, old: &Path, new: &Path) {
        let files = self.files.iter();
        let named = files.map(|path| if path == old { new } else { path }.to_path_buf());
        self.files = named.collect();
        // Another file may have had that name before.
        self.failed.remove(new);
    }

    /// The dimensions its file says it has.
    pub fn dimensions(&self, path: &Path) -> Option<(u32, u32)> {
        let known = &self.known[self.files.iter().position(|file| file == path)?];
        known.facts.size.filter(|_| known.read)
    }

    pub fn facts(&self, index: usize) -> Facts {
        self.known.get(index).copied().unwrap_or_default().facts
    }

    /// The files that haven't been read, in the order given.
    pub fn unread(&self, order: impl Iterator<Item = usize>) -> Vec<usize> {
        order.filter(|index| !self.known[*index].read).collect()
    }

    pub fn learn(&mut self, batch: Vec<(usize, Facts)>) {
        for (index, facts) in batch {
            if let Some(known) = self.known.get_mut(index) {
                // A loaded picture may have given a size the file doesn't.
                let size = facts.size.or(known.facts.size);
                known.facts = Facts { size, ..facts };
                known.read = true;
            }
            // One from before this has no duration.
            if self.badges.contains_key(&index) {
                self.mark(index, None);
            }
        }
        self.update_sizes();
    }

    /// Take what a loaded picture tells.
    pub fn learn_picture(&mut self, index: usize, picture: &Picture) {
        let (size, kind) = (Some(picture.original), picture.kind);
        let known = &mut self.known[index];
        match kind {
            // Made from the file itself, so nothing is left to read.
            Kind::Video { duration } if !known.read => {
                self.learn(vec![(index, Facts { size, duration })]);
            }
            Kind::Video { .. } => {}
            // The file may not give a size, or have changed since it did.
            _ if known.facts.size != size
                && (known.facts.size.is_none() || picture.quality == Quality::Sharp) =>
            {
                known.facts.size = size;
                self.update_sizes();
            }
            _ => {}
        }
        if picture.quality == Quality::Sharp && kind == Kind::Still {
            // An older version may have been an animation.
            self.badges.remove(&index);
        }
        if self.badge(index).is_none() {
            self.mark(index, Some(kind));
        }
    }

    /// The file can't be loaded. `index` is where it is, if it still is.
    pub fn fail(&mut self, path: PathBuf, index: Option<usize>) {
        if let Some(index) = index {
            self.badges.remove(&index);
        }
        self.failed.insert(path);
    }

    fn update_sizes(&mut self) {
        self.sizes = self.known.iter().map(|known| known.facts.size).collect();
    }

    /// Whether every photo it would open with has a size or was read.
    pub fn can_show(&self, shape: Shape, area: iced::Size) -> bool {
        opening_view(self.sizes.clone(), shape, self.open_at, area)
            .all(|index| self.sizes[index].is_some() || self.known[index].read)
    }

    /// Where a file is, when it was last seen at `index`.
    pub fn place(&self, path: &Path, index: usize) -> Option<usize> {
        if self.files.get(index).is_some_and(|file| file == path) {
            return Some(index);
        }
        self.files.iter().position(|file| file == path)
    }

    pub fn badge(&self, index: usize) -> Option<&Badge> {
        self.badges.get(&index)
    }

    pub fn mark(&mut self, index: usize, kind: Option<Kind>) {
        let badge = if crate::video::is_video(&self.files[index]) {
            Badge::video(self.facts(index).duration)
        } else if kind == Some(Kind::Animation) {
            Badge::animation()
        } else {
            return;
        };
        self.badges.insert(index, badge);
    }

    /// Whether there may still be a picture coming for a photo that has none.
    pub fn is_loading(&self, index: usize, source: &Source, store: &Store) -> bool {
        let path = &self.files[index];
        if !can_make(path, source) {
            return false;
        }
        self.fitting.contains(path)
            || store.is_making(&thumb_key(source, path))
            || self.loading && !self.failed.contains(path)
    }

    /// What there is to load for the photos in view: something to show for each
    /// of them first, then the sharp copies.
    pub fn work<'a>(
        &'a self,
        source: &'a Source,
        store: &'a Store,
    ) -> impl Iterator<Item = (Visible, Step)> + 'a {
        let free = move |tile: &Visible| {
            let path = &self.files[tile.index];
            !self.failed.contains(path) && !store.is_making(&thumb_key(source, path))
        };
        let previews = self.visible.iter().copied().filter(free).filter(|tile| {
            let path = &self.files[tile.index];
            !self.previewed.contains(path)
                && store.copies.picture(&thumb_key(source, path)).is_none()
        });
        let sharp = self.visible.iter().copied().filter(free).filter(|tile| {
            let path = &self.files[tile.index];
            if !can_make(path, source) {
                return false;
            }
            let key = thumb_key(source, path);
            if store.copies.is_outdated(&key) {
                return !self.writing.contains(path);
            }
            match store.copies.picture(&key) {
                Some(picture) if picture.quality == Quality::Sharp => {
                    // Asked for this tall before, so it doesn't get any better.
                    let tried = self.sharpened.get(path);
                    !picture.covers(tile.size) && tried.is_none_or(|tried| *tried < tile.size.1)
                }
                _ => true,
            }
        });
        previews
            .map(|tile| (tile, Step::Preview))
            .chain(sharp.map(|tile| (tile, Step::Sharp)))
    }
}

/// Videos inside archives only have the thumbnail that playing them left.
fn can_make(path: &Path, source: &Source) -> bool {
    !crate::video::is_video(path) || matches!(source, Source::Fs)
}

pub fn shape(config: &GalleryConfig) -> Shape {
    Shape {
        row_height: config.row_height(),
        portrait_growth: config.portrait_growth(),
    }
}

/// What to make for a tile of `wanted` pixels when `held` is already in memory,
/// given as its height and the height of the image itself.
///
/// Copies are made as tall as portrait rows get, so the same one serves every
/// window width. Only a taller tile needs more.
pub fn target(
    config: &GalleryConfig,
    scale: f32,
    wanted: (u32, u32),
    held: Option<(u32, u32)>,
) -> Target {
    let growth = 1.5f32.powf(config.portrait_growth());
    let usual = (config.row_height() * growth * scale).round() as u32;
    let saved = held.is_some_and(|(height, original)| height >= usual.min(original));
    Target {
        height: usual.max(wanted.1),
        saved_height: (!saved).then_some(usual),
        // One in memory that wasn't enough came from disk or is just as large.
        good_enough: held.is_none().then_some(wanted),
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::image::Handle;

    use super::*;
    use crate::media::copies::Picture;

    fn gallery(names: &[&str]) -> (Gallery, Store) {
        let mut store = Store::default();
        store.copies.set_limit(u64::MAX);
        let files: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
        let gallery = Gallery::new(files.into(), 0, store.copies.claimant());
        (gallery, store)
    }

    fn sized(width: u32, height: u32) -> Facts {
        Facts {
            size: Some((width, height)),
            ..Facts::default()
        }
    }

    fn picture(quality: Quality, height: u32) -> Picture {
        Picture {
            handle: Handle::from_rgba(1, 1, vec![0; 4]),
            size: (height, height),
            original: (1000, 1000),
            quality,
            kind: Kind::Still,
        }
    }

    fn see(gallery: &mut Gallery, tiles: &[usize]) {
        gallery.visible = tiles
            .iter()
            .map(|index| Visible {
                index: *index,
                size: (200, 200),
            })
            .collect();
    }

    fn work(gallery: &Gallery, store: &Store) -> Vec<(usize, Step)> {
        gallery
            .work(&Source::Fs, store)
            .map(|(tile, step)| (tile.index, step))
            .collect()
    }

    #[test]
    fn every_photo_in_view_gets_a_preview_before_any_gets_sharp() {
        let (mut gallery, mut store) = gallery(&["a.png", "b.png", "c.png"]);
        see(&mut gallery, &[1, 0]);
        assert_eq!(
            work(&gallery, &store),
            [
                (1, Step::Preview),
                (0, Step::Preview),
                (1, Step::Sharp),
                (0, Step::Sharp)
            ]
        );
        gallery.previewed.insert("b.png".into());
        store.copies.insert(
            "a.png".into(),
            picture(Quality::Preview, 50),
            &gallery.claimant,
        );
        assert_eq!(work(&gallery, &store), [(1, Step::Sharp), (0, Step::Sharp)]);
        store.copies.insert(
            "b.png".into(),
            picture(Quality::Sharp, 200),
            &gallery.claimant,
        );
        assert_eq!(work(&gallery, &store), [(0, Step::Sharp)]);
        gallery.failed.insert("a.png".into());
        assert!(work(&gallery, &store).is_empty());
    }

    #[test]
    fn only_a_photo_that_can_still_get_a_picture_is_loading() {
        let (mut gallery, mut store) = gallery(&["a.png", "b.mp4", "c.png"]);
        let loading = |gallery: &Gallery, store: &Store, source: &Source| -> Vec<usize> {
            let all = 0..gallery.files.len();
            all.filter(|index| gallery.is_loading(*index, source, store))
                .collect()
        };
        gallery.loading = true;
        assert_eq!(loading(&gallery, &store, &Source::Fs), [0, 1, 2]);
        gallery.failed.insert("a.png".into());
        assert_eq!(loading(&gallery, &store, &Source::Fs), [1, 2]);

        // With nothing left to load, only what is on its way counts.
        gallery.loading = false;
        assert!(loading(&gallery, &store, &Source::Fs).is_empty());
        gallery.fitting.insert("c.png".into());
        let making = store.start_making("b.mp4".into());
        assert_eq!(loading(&gallery, &store, &Source::Fs), [1, 2]);
        drop(making);
        gallery.fitting.clear();
        assert!(loading(&gallery, &store, &Source::Fs).is_empty());
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_video_inside_an_archive_is_never_loading() {
        use std::io::Write;
        let (mut gallery, mut store) = gallery(&["b.mp4", "c.png"]);
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("c.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"not looked at").unwrap();
        zip.finish().unwrap();
        let archive = crate::media::archive::ArchiveIndex::open(&path).unwrap();
        let archive = Source::Archive(Arc::new(archive));
        gallery.loading = true;
        let making = store.start_making(thumb_key(&archive, Path::new("b.mp4")));
        assert!(!gallery.is_loading(0, &archive, &store));
        assert!(gallery.is_loading(1, &archive, &store));
        assert!(gallery.is_loading(0, &Source::Fs, &store));

        let size = (300, 200);
        gallery.visible = [0, 1].map(|index| Visible { index, size }).to_vec();
        drop(making);
        let sharp = |source: &Source| -> Vec<usize> {
            let work = gallery.work(source, &store);
            work.filter(|(_, step)| *step == Step::Sharp)
                .map(|(tile, _)| tile.index)
                .collect()
        };
        assert_eq!(sharp(&archive), [1]);
        assert_eq!(sharp(&Source::Fs), [0, 1]);
    }

    #[test]
    fn a_copy_that_cannot_get_better_is_not_made_again() {
        let (mut gallery, mut store) = gallery(&["a.png"]);
        see(&mut gallery, &[0]);
        store.copies.insert(
            "a.png".into(),
            picture(Quality::Sharp, 100),
            &gallery.claimant,
        );
        assert_eq!(work(&gallery, &store), [(0, Step::Sharp)]);
        gallery.sharpened.insert("a.png".into(), 200);
        assert!(work(&gallery, &store).is_empty());
    }

    #[test]
    fn copies_suit_every_window_width_and_are_saved_once() {
        let config = GalleryConfig::default();
        let made = target(&config, 2.0, (300, 200), None);
        assert_eq!((made.height, made.saved_height), (600, Some(600)));
        assert_eq!(made.good_enough, Some((300, 200)));
        // A taller tile than any copy covers.
        let made = target(&config, 1.0, (900, 700), Some((300, 4000)));
        assert_eq!((made.height, made.saved_height), (700, None));
        // Saved while the display was scaled less.
        let made = target(&config, 2.0, (900, 600), Some((300, 4000)));
        assert_eq!(made.saved_height, Some(600));
    }

    #[test]
    fn a_changed_file_list_keeps_what_is_known() {
        let (mut gallery, _) = gallery(&["a.png", "b.mp4", "c.png"]);
        gallery.learn(vec![(0, sized(3, 2)), (1, sized(16, 9))]);
        gallery.mark(1, None);
        see(&mut gallery, &[0, 1]);
        gallery.follow(["b.mp4", "d.png"].map(PathBuf::from).into(), 1);
        assert_eq!(*gallery.sizes, [Some((16, 9)), None]);
        assert_eq!(gallery.unread(0..2), [1]);
        assert!(gallery.visible.is_empty() && gallery.badge(1).is_none());
    }

    #[test]
    fn a_changed_file_is_read_again_and_keeps_its_place_until_then() {
        let (mut gallery, _) = gallery(&["a.nef", "b.png"]);
        gallery.learn(vec![(0, sized(3, 2)), (1, sized(16, 9))]);
        gallery.failed.insert("a.nef".into());
        let readings = gallery.readings;
        gallery.forget(&["a.nef".into()].into(), false);
        assert_ne!(gallery.readings, readings, "what is on its way is old");
        assert_eq!(gallery.unread(0..2), [0]);
        assert!(gallery.failed.is_empty());
        assert_eq!(gallery.sizes[0], Some((3, 2)));

        // Its file gives no size, so the picture has to.
        gallery.learn(vec![(0, Facts::default())]);
        let new = Picture {
            original: (2, 3),
            ..picture(Quality::Sharp, 200)
        };
        gallery.learn_picture(0, &new);
        assert_eq!(gallery.sizes[0], Some((2, 3)));

        gallery.writing.insert("not in the list yet.png".into());
        gallery.forget(&HashSet::new(), true);
        assert_eq!(gallery.unread(0..2), [0, 1]);
        assert!(gallery.writing.is_empty());
    }

    #[test]
    fn it_can_be_shown_once_the_first_view_is_read() {
        let names: Vec<String> = (0..500).map(|index| format!("{index}.png")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut gallery, _) = gallery(&names);
        gallery.open_at = 250;
        let area = iced::Size::new(1000.0, 800.0);
        let shape = Shape::default();
        let view = opening_view(gallery.sizes.clone(), shape, 250, area);
        assert!(view.contains(&250) && view.len() < 40, "{view:?}");
        gallery.learn((249..252).map(|index| (index, sized(3000, 2000))).collect());
        assert!(!gallery.can_show(shape, area));
        // Some of them have no size to give.
        let read = |index| match index % 3 {
            0 => (index, Facts::default()),
            _ => (index, sized(3000, 2000)),
        };
        gallery.learn((210..290).map(read).collect());
        assert!(gallery.can_show(shape, area));
    }

    #[test]
    fn a_picture_gives_the_size_its_file_does_not() {
        let (mut gallery, _) = gallery(&["a.nef"]);
        let small = Picture {
            original: (30, 20),
            ..picture(Quality::Sharp, 20)
        };
        gallery.learn_picture(0, &small);
        assert_eq!(gallery.sizes[0], Some((30, 20)));
        gallery.follow(["b.nef", "a.nef"].map(PathBuf::from).into(), 1);
        assert_eq!(gallery.unread(0..2), [0, 1], "that didn't read it");
        gallery.learn(vec![(1, Facts::default())]);
        assert_eq!(gallery.sizes[1], Some((30, 20)));
        assert_eq!(gallery.unread(0..2), [0]);
    }

    #[test]
    fn only_things_that_play_get_a_badge() {
        let (mut gallery, _) = gallery(&["a.gif", "b.png"]);
        gallery.mark(0, Some(Kind::Animation));
        gallery.mark(1, Some(Kind::Still));
        assert_eq!(gallery.badge(0), Some(&Badge::animation()));
        assert_eq!(gallery.badge(1), None);
    }

    #[test]
    fn nothing_is_saved_without_permission() {
        let mut store = Store::default();
        let mut config = GalleryConfig::default();
        store.adopt(&config, false);
        assert!(store.disk().is_none());
        config.disk_limit.0 = 0;
        store.adopt(&config, true);
        assert!(store.disk().is_none());
    }
}
