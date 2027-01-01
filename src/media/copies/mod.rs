//! Gallery-size copies of images, shared by every window's gallery.
//!
//! Each window's gallery claims the copies it has shown and keeps its own
//! texture of them, since a texture matches one tile's exact pixels. RAM and
//! VRAM count toward a single limit. Past it, the least recently seen copies
//! go first, but never one that is on screen.

#[cfg(feature = "disk-thumbs")]
pub mod disk;
#[cfg(not(feature = "disk-thumbs"))]
#[path = "disk_stub.rs"]
pub mod disk;
pub mod make;
pub mod play;
pub mod sizes;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::advanced::image::Id;
use iced::widget::image::Handle;

use crate::media::disk_thumbs::DiskThumbs;
use crate::ui::image_surface::Keepalive;
use disk::DiskCopies;

/// Where pictures made before may be saved.
#[derive(Debug, Clone, Default)]
pub struct Saved {
    pub copies: Option<DiskCopies>,
    pub thumbs: Option<DiskThumbs>,
}

impl Saved {
    fn is_any(&self) -> bool {
        self.copies.is_some() || self.thumbs.is_some()
    }
}

/// What kind of file a copy is the picture of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Still,
    Animation,
    /// Only a picture made from the video itself says how long it is, or `None`
    /// when the file doesn't tell.
    #[cfg_attr(not(any(feature = "video", feature = "disk-thumbs")), allow(dead_code))]
    Video {
        duration: Option<Duration>,
    },
}

/// How good a copy is, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    /// A thumbnail standing in until the real copy is made.
    Preview,
    Sharp,
}

/// The pixels of one image, shrunk for the gallery.
#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    pub size: (u32, u32),
    /// The image's true size.
    pub original: (u32, u32),
    pub quality: Quality,
    pub kind: Kind,
}

impl Picture {
    fn bytes(&self) -> u64 {
        bytes_of(self.size)
    }

    /// Whether a tile of `wanted` pixels can be made from this without
    /// enlarging it more than the original itself would be.
    pub fn covers(&self, wanted: (u32, u32)) -> bool {
        self.quality == Quality::Sharp
            && (self.size.1 >= wanted.1.min(self.original.1)
                || self.size.0 >= wanted.0.min(self.original.0))
    }
}

/// RGBA8 bytes for `size` pixels.
fn bytes_of((width, height): (u32, u32)) -> u64 {
    u64::from(width) * u64::from(height) * 4
}

/// Identifies one gallery to the shared copies. Dropping it gives up all its
/// claims at the next [`Copies::collect`].
#[derive(Debug)]
pub struct Claimant {
    id: u64,
    gone: Arc<Mutex<Vec<u64>>>,
}

impl Drop for Claimant {
    fn drop(&mut self) {
        if let Ok(mut gone) = self.gone.lock() {
            gone.push(self.id);
        }
    }
}

struct Claim {
    claimant: u64,
    texture: Option<Keepalive>,
    /// The pixels and size `texture` was made from.
    made_for: Option<(Id, (u32, u32))>,
}

/// A texture to make for a tile.
#[derive(Debug, Clone)]
pub struct Fit {
    pub picture: Handle,
    /// Size of `picture`.
    pub from: (u32, u32),
    /// The size to draw it at, no larger than `from`.
    pub to: (u32, u32),
}

struct Held {
    picture: Picture,
    claims: Vec<Claim>,
    /// Clock value when it was last on screen.
    seen: u64,
    /// The file has changed since. The picture is shown until there is a new one.
    outdated: bool,
}

impl Held {
    fn bytes(&self) -> u64 {
        let textures = self
            .claims
            .iter()
            .filter_map(|claim| claim.texture.as_ref());
        self.picture.bytes()
            + textures
                .filter_map(|texture| texture.size())
                .map(bytes_of)
                .sum::<u64>()
    }

    fn claim(&mut self, claimant: u64) -> &mut Claim {
        let index = self
            .claims
            .iter()
            .position(|claim| claim.claimant == claimant)
            .unwrap_or_else(|| {
                self.claims.push(Claim {
                    claimant,
                    texture: None,
                    made_for: None,
                });
                self.claims.len() - 1
            });
        &mut self.claims[index]
    }
}

/// Every gallery copy in memory, keyed by [`crate::media::pipeline::thumb_key`].
#[derive(Default)]
pub struct Copies {
    held: HashMap<PathBuf, Held>,
    /// What each gallery has on screen.
    on_screen: HashMap<u64, HashSet<PathBuf>>,
    limit: u64,
    clock: u64,
    gone: Arc<Mutex<Vec<u64>>>,
}

impl Copies {
    #[cfg(test)]
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    pub fn claimant(&self) -> Claimant {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Claimant {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            gone: self.gone.clone(),
        }
    }

    pub fn set_limit(&mut self, limit: u64) {
        self.limit = limit;
        self.enforce_limit();
    }

    /// Bytes held in RAM and VRAM together.
    pub fn bytes(&self) -> u64 {
        self.held.values().map(Held::bytes).sum()
    }

    pub fn picture(&self, key: &Path) -> Option<&Picture> {
        self.held.get(key).map(|held| &held.picture)
    }

    /// The picture, unless its file has changed since.
    pub fn current(&self, key: &Path) -> Option<&Picture> {
        let held = self.held.get(key).filter(|held| !held.outdated)?;
        Some(&held.picture)
    }

    pub fn is_outdated(&self, key: &Path) -> bool {
        self.held.get(key).is_some_and(|held| held.outdated)
    }

    pub fn mark_outdated(&mut self, key: &Path) {
        if let Some(held) = self.held.get_mut(key) {
            held.outdated = true;
        }
    }

    /// Drop an outdated picture that can't be shown for the new version, as `is_over`
    /// tells.
    pub fn drop_outdated(&mut self, key: &Path, is_over: impl FnOnce(&Picture) -> bool) {
        let held = self.held.get(key);
        if held.is_some_and(|held| held.outdated && is_over(&held.picture)) {
            self.held.remove(key);
        }
    }

    /// `claimant`'s texture of an image, or another window's until it has one.
    pub fn texture(&self, key: &Path, claimant: &Claimant) -> Option<&Keepalive> {
        let claims = &self.held.get(key)?.claims;
        claims
            .iter()
            .find(|claim| claim.claimant == claimant.id && claim.texture.is_some())
            .or_else(|| claims.iter().find(|claim| claim.texture.is_some()))
            .and_then(|claim| claim.texture.as_ref())
    }

    /// The texture `claimant` needs for a tile of `wanted` pixels, or `None`
    /// when it already has it.
    pub fn fit(&self, key: &Path, claimant: &Claimant, wanted: (u32, u32)) -> Option<Fit> {
        let Held {
            picture, claims, ..
        } = self.held.get(key)?;
        let wanted = (
            wanted.0.min(picture.original.0).max(1),
            wanted.1.min(picture.original.1).max(1),
        );
        let to = if picture.size.0 < wanted.0 || picture.size.1 < wanted.1 {
            picture.size
        } else {
            wanted
        };
        let ready = claims.iter().any(|claim| {
            claim.claimant == claimant.id
                && claim.texture.is_some()
                && claim.made_for == Some((picture.handle.id(), to))
        });
        (!ready).then(|| Fit {
            picture: picture.handle.clone(),
            from: picture.size,
            to,
        })
    }

    /// Keep `picture` for `claimant`, unless a better one is already here.
    pub fn insert(&mut self, key: PathBuf, picture: Picture, claimant: &Claimant) {
        // Its texture is shown until the new one is made, but not in another shape.
        self.drop_outdated(&key, |old| old.original != picture.original);
        self.clock += 1;
        let seen = self.clock;
        match self.held.get_mut(&key) {
            Some(held) if held.picture.quality > picture.quality => {}
            Some(held) => {
                held.picture = picture;
                held.outdated = false;
            }
            None => {
                let held = Held {
                    picture,
                    claims: Vec::new(),
                    seen,
                    outdated: false,
                };
                self.held.insert(key.clone(), held);
            }
        }
        if let Some(held) = self.held.get_mut(&key) {
            held.claim(claimant.id);
        }
        self.enforce_limit();
    }

    /// Install `claimant`'s texture. Does nothing if the image was freed while
    /// the texture was being made.
    pub fn set_texture(&mut self, key: &Path, texture: Keepalive, fit: &Fit, claimant: &Claimant) {
        if let Some(held) = self.held.get_mut(key) {
            let claim = held.claim(claimant.id);
            claim.texture = Some(texture);
            claim.made_for = Some((fit.picture.id(), fit.to));
            self.enforce_limit();
        }
    }

    /// Record what `claimant` has on screen now.
    pub fn show(&mut self, on_screen: HashSet<PathBuf>, claimant: &Claimant) {
        self.clock += 1;
        for key in &on_screen {
            if let Some(held) = self.held.get_mut(key) {
                held.seen = self.clock;
                held.claim(claimant.id);
            }
        }
        self.on_screen.insert(claimant.id, on_screen);
        self.enforce_limit();
    }

    /// Free `claimant`'s textures and stop counting its images as on screen.
    /// The pixels stay in RAM.
    pub fn hide(&mut self, claimant: &Claimant) {
        self.on_screen.remove(&claimant.id);
        for held in self.held.values_mut() {
            for claim in &mut held.claims {
                if claim.claimant == claimant.id {
                    claim.texture = None;
                    claim.made_for = None;
                }
            }
        }
        self.enforce_limit();
    }

    /// Give up `claimant`'s claim on everything it doesn't have on screen.
    /// Copies nobody claims are freed.
    pub fn release(&mut self, claimant: &Claimant) {
        self.release_id(claimant.id);
    }

    fn release_id(&mut self, claimant: u64) {
        let on_screen = self.on_screen.get(&claimant);
        self.held.retain(|key, held| {
            if !on_screen.is_some_and(|keys| keys.contains(key)) {
                held.claims.retain(|claim| claim.claimant != claimant);
            }
            !held.claims.is_empty()
        });
    }

    /// Drop the claims of galleries that no longer exist.
    pub fn collect(&mut self) {
        let gone = match self.gone.lock() {
            Ok(mut gone) => std::mem::take(&mut *gone),
            Err(_) => return,
        };
        for claimant in gone {
            self.on_screen.remove(&claimant);
            self.release_id(claimant);
        }
    }

    /// Keep the copy of a renamed file. One of another file that had the new name
    /// before goes.
    pub fn rename(&mut self, old: &Path, new: PathBuf) {
        self.held.remove(&new);
        if let Some(held) = self.held.remove(old) {
            self.held.insert(new, held);
        }
    }

    /// Forget an image whose file was deleted.
    pub fn remove(&mut self, key: &Path) {
        self.held.remove(key);
    }

    fn enforce_limit(&mut self) {
        let mut bytes = self.bytes();
        if bytes <= self.limit {
            return;
        }
        let mut hidden: Vec<_> = self
            .held
            .iter()
            .filter(|(key, _)| !self.on_screen.values().any(|keys| keys.contains(*key)))
            .map(|(key, held)| (held.seen, key.clone()))
            .collect();
        hidden.sort_unstable();
        for (_, key) in hidden {
            if bytes <= self.limit {
                break;
            }
            if let Some(held) = self.held.remove(&key) {
                bytes -= held.bytes();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::image_surface::test_keepalive;

    /// Bytes of one test picture.
    const EACH: u64 = 10 * 10 * 4;

    fn picture(quality: Quality) -> Picture {
        Picture {
            handle: Handle::from_rgba(10, 10, vec![0; 400]),
            size: (10, 10),
            original: (100, 100),
            quality,
            kind: Kind::Still,
        }
    }

    fn any_fit() -> Fit {
        Fit {
            picture: Handle::from_rgba(1, 1, vec![0; 4]),
            from: (1, 1),
            to: (1, 1),
        }
    }

    fn keys(names: &[&str]) -> HashSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn held(copies: &Copies) -> Vec<String> {
        let mut names: Vec<_> = copies
            .held
            .keys()
            .map(|key| key.display().to_string())
            .collect();
        names.sort();
        names
    }

    fn insert(copies: &mut Copies, name: &str, claimant: &Claimant) {
        copies.insert(name.into(), picture(Quality::Sharp), claimant);
    }

    #[test]
    fn the_least_recently_seen_go_first() {
        let mut copies = Copies::new(3 * EACH);
        let window = copies.claimant();
        for name in ["a", "b", "c"] {
            insert(&mut copies, name, &window);
        }
        copies.show(keys(&["a"]), &window);
        copies.show(keys(&["c"]), &window);
        insert(&mut copies, "d", &window);
        assert_eq!(held(&copies), ["a", "c", "d"]);
        assert_eq!(copies.bytes(), 3 * EACH);
    }

    #[test]
    fn images_on_screen_outlast_any_limit() {
        for limit in [0, 1, EACH] {
            let mut copies = Copies::new(limit);
            let (one, two) = (copies.claimant(), copies.claimant());
            copies.show(keys(&["a", "b"]), &one);
            copies.show(keys(&["c"]), &two);
            for name in ["a", "b", "c"] {
                insert(&mut copies, name, &one);
            }
            assert_eq!(held(&copies), ["a", "b", "c"], "limit {limit}");
            copies.show(keys(&["b"]), &one);
            assert!(!held(&copies).contains(&"a".into()), "limit {limit}");
        }
    }

    #[test]
    fn a_lower_limit_applies_at_once() {
        let mut copies = Copies::new(10 * EACH);
        let window = copies.claimant();
        for name in ["a", "b", "c"] {
            insert(&mut copies, name, &window);
        }
        copies.set_limit(EACH);
        assert_eq!(held(&copies), ["c"]);
    }

    #[test]
    fn a_preview_never_replaces_a_sharp_copy() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        copies.insert("a".into(), picture(Quality::Preview), &window);
        copies.insert("a".into(), picture(Quality::Sharp), &window);
        copies.insert("a".into(), picture(Quality::Preview), &window);
        let quality = copies.picture(Path::new("a")).unwrap().quality;
        assert_eq!(quality, Quality::Sharp);
    }

    #[test]
    fn a_window_borrows_another_windows_texture_until_it_has_its_own() {
        let mut copies = Copies::new(u64::MAX);
        let (one, two) = (copies.claimant(), copies.claimant());
        let key = Path::new("a");
        insert(&mut copies, "a", &one);
        assert!(copies.texture(key, &two).is_none());
        let (first, second) = (test_keepalive(), test_keepalive());
        copies.set_texture(key, first.clone(), &any_fit(), &one);
        assert!(Arc::ptr_eq(copies.texture(key, &two).unwrap(), &first));
        copies.set_texture(key, second.clone(), &any_fit(), &two);
        assert!(Arc::ptr_eq(copies.texture(key, &two).unwrap(), &second));
        assert!(Arc::ptr_eq(copies.texture(key, &one).unwrap(), &first));
    }

    #[test]
    fn a_tile_gets_a_new_texture_when_its_size_or_picture_changes() {
        let mut copies = Copies::new(u64::MAX);
        let (one, two) = (copies.claimant(), copies.claimant());
        let key = Path::new("a");
        assert!(copies.fit(key, &one, (5, 5)).is_none(), "nothing to show");
        insert(&mut copies, "a", &one);

        let fit = copies.fit(key, &one, (5, 5)).unwrap();
        assert_eq!((fit.from, fit.to), ((10, 10), (5, 5)));
        copies.set_texture(key, test_keepalive(), &fit, &one);
        assert!(copies.fit(key, &one, (5, 5)).is_none());
        assert!(copies.fit(key, &two, (5, 5)).is_some());
        assert!(copies.fit(key, &one, (6, 6)).is_some());
        // Never larger than the pixels there are.
        assert_eq!(copies.fit(key, &one, (50, 50)).unwrap().to, (10, 10));

        copies.insert("a".into(), picture(Quality::Sharp), &one);
        assert!(copies.fit(key, &one, (5, 5)).is_some());
    }

    #[test]
    fn hiding_frees_textures_and_keeps_the_pixels() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        let texture = test_keepalive();
        insert(&mut copies, "a", &window);
        copies.show(keys(&["a"]), &window);
        copies.set_texture(Path::new("a"), texture.clone(), &any_fit(), &window);
        copies.hide(&window);
        assert_eq!(Arc::strong_count(&texture), 1);
        assert_eq!(held(&copies), ["a"]);
        copies.set_limit(0);
        assert!(held(&copies).is_empty(), "hidden images are not on screen");
    }

    #[test]
    fn a_texture_for_a_freed_image_is_dropped() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        let texture = test_keepalive();
        copies.set_texture(Path::new("a"), texture.clone(), &any_fit(), &window);
        assert_eq!(Arc::strong_count(&texture), 1);
        assert!(held(&copies).is_empty());
    }

    #[test]
    fn releasing_keeps_what_is_on_screen_or_claimed_elsewhere() {
        let mut copies = Copies::new(u64::MAX);
        let (one, two) = (copies.claimant(), copies.claimant());
        for name in ["a", "b", "c"] {
            insert(&mut copies, name, &one);
        }
        copies.show(keys(&["a"]), &one);
        copies.show(keys(&["b"]), &two);
        copies.release(&one);
        assert_eq!(held(&copies), ["a", "b"]);
    }

    #[test]
    fn a_dropped_gallery_gives_up_everything() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        insert(&mut copies, "a", &window);
        copies.show(keys(&["a"]), &window);
        copies.collect();
        assert_eq!(held(&copies), ["a"]);
        drop(window);
        copies.collect();
        assert!(held(&copies).is_empty());
        assert_eq!(copies.bytes(), 0);
    }

    #[test]
    fn a_copy_of_an_older_version_is_not_current() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        let key = Path::new("a");
        insert(&mut copies, "a", &window);
        assert!(copies.current(key).is_some());
        copies.mark_outdated(key);
        assert!(copies.current(key).is_none() && copies.picture(key).is_some());
        insert(&mut copies, "a", &window);
        assert!(copies.current(key).is_some());
    }

    #[test]
    fn an_old_texture_stays_until_the_new_one_is_made_if_it_has_the_same_shape() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        let key = Path::new("a");
        for (original, stays) in [((100, 100), true), ((100, 50), false)] {
            insert(&mut copies, "a", &window);
            copies.set_texture(key, test_keepalive(), &any_fit(), &window);
            copies.mark_outdated(key);
            assert!(copies.texture(key, &window).is_some());
            let new = Picture {
                original,
                ..picture(Quality::Sharp)
            };
            copies.insert(key.into(), new, &window);
            assert_eq!(copies.texture(key, &window).is_some(), stays);
            assert!(copies.fit(key, &window, (10, 10)).is_some());
        }
    }

    #[test]
    fn an_outdated_copy_counts_toward_the_limit() {
        let mut copies = Copies::new(EACH);
        let window = copies.claimant();
        insert(&mut copies, "a", &window);
        copies.mark_outdated(Path::new("a"));
        assert_eq!(copies.bytes(), EACH);
        insert(&mut copies, "b", &window);
        assert_eq!(held(&copies), ["b"]);
    }

    #[test]
    fn a_deleted_file_is_forgotten() {
        let mut copies = Copies::new(u64::MAX);
        let window = copies.claimant();
        insert(&mut copies, "a", &window);
        copies.remove(Path::new("a"));
        assert!(copies.picture(Path::new("a")).is_none());
    }

    #[test]
    fn only_a_sharp_and_large_enough_copy_covers_a_tile() {
        let copy = |size, original, quality| Picture {
            size,
            original,
            quality,
            ..picture(quality)
        };
        let sharp = copy((450, 300), (4500, 3000), Quality::Sharp);
        assert!(sharp.covers((300, 200)));
        assert!(sharp.covers((450, 300)));
        assert!(!sharp.covers((600, 400)));
        // Rounding can leave one side a pixel short.
        assert!(sharp.covers((450, 301)));
        let small = copy((90, 60), (90, 60), Quality::Sharp);
        assert!(small.covers((180, 120)));
        assert!(!copy((450, 300), (4500, 3000), Quality::Preview).covers((30, 20)));
    }
}
