//! Cancellable, prioritized image loading.
//!
//! Loads go through three steps: async file read, decode on a blocking
//! worker, GPU upload (done by the caller), with staleness checks between
//! steps. Every navigation bumps a generation counter scoped to its window,
//! and loads fired for an older generation of the same window bail out with
//! [`MediaError::Cancelled`] at the next checkpoint instead of wasting a
//! worker on a result nobody wants. Scoping cancellation to the window keeps
//! one window's browsing from restarting another window's in-flight decodes.
//! The caller re-fires cancelled loads that are still relevant.
//!
//! Two semaphore lanes keep the image being viewed ahead of prefetch:
//! a stampede of prefetch requests can never starve the current image.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use iced::window;
use tokio::io::AsyncReadExt;
use tokio::sync::Semaphore;

use super::archive::ArchiveIndex;
use super::disk_thumbs::DiskThumbs;
use super::registry::{self, DecodeIntent, DecodeOpts, ReadSeek};
use super::stamp::Stamp;
use super::{DecodedMedia, MediaError, ThumbData, thumbs};

/// Which queue a load belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// The image the user is looking at right now.
    Current,
    /// A neighbor being warmed up in the background.
    Prefetch,
}

/// Where a viewer session's bytes come from: the filesystem, or entries
/// inside an opened archive. Navigation paths are filesystem paths in the
/// first case and archive entry names in the second.
#[derive(Debug, Clone)]
pub enum Source {
    Fs,
    Archive(Arc<ArchiveIndex>),
}

impl Source {
    /// Whether `other` is the same opened archive, or both are plain files.
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Source::Fs, Source::Fs) => true,
            (Source::Archive(a), Source::Archive(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Which version of a file or entry there is now. An archive's entries
    /// change only when the archive does. Blocking.
    pub fn stamp(&self, path: &Path) -> Option<Stamp> {
        match self {
            Source::Fs => Stamp::of(path),
            Source::Archive(index) => {
                Some(index.entry_stamp(path, Stamp::of(&index.archive_path)?))
            }
        }
    }

    /// Open a file or entry for reading, with its size in bytes. Blocking.
    pub fn open(&self, path: &Path) -> std::io::Result<(Box<dyn ReadSeek>, u64)> {
        match self {
            Source::Fs => {
                let file = std::fs::File::open(path)?;
                let bytes = file.metadata()?.len();
                Ok((Box::new(file), bytes))
            }
            Source::Archive(index) => {
                let entry = index.read(path).map_err(std::io::Error::other)?;
                let bytes = entry.len() as u64;
                Ok((Box::new(std::io::Cursor::new(entry)), bytes))
            }
        }
    }

    /// Read a whole file or entry, with the version that was read. A file
    /// written to meanwhile has moved on from it. Blocking.
    ///
    /// # Errors
    ///
    /// [`MediaError::Read`] if any of it can't be read.
    pub fn read(&self, path: &Path) -> Result<(Vec<u8>, Option<Stamp>), MediaError> {
        let failed = |e: &dyn std::fmt::Display| MediaError::Read(e.to_string());
        match self {
            Source::Fs => {
                let mut file = std::fs::File::open(path).map_err(|e| failed(&e))?;
                let stamp = file.metadata().ok().map(|meta| Stamp::from_metadata(&meta));
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).map_err(|e| failed(&e))?;
                Ok((bytes, stamp))
            }
            Source::Archive(index) => {
                let stamp = self.stamp(path);
                Ok((index.read(path).map_err(|e| failed(&e))?, stamp))
            }
        }
    }

    /// [`Self::read`] on a worker.
    async fn read_all(&self, path: &Path) -> Result<(Vec<u8>, Option<Stamp>), MediaError> {
        let (source, path) = (self.clone(), path.to_path_buf());
        tokio::task::spawn_blocking(move || source.read(&path))
            .await
            .map_err(|e| MediaError::Read(e.to_string()))?
    }

    /// Read up to `n` bytes from the start of a file/entry.
    async fn read_start(&self, path: &Path, n: usize) -> Result<Vec<u8>, MediaError> {
        match self {
            Source::Fs => read_prefix(path, n)
                .await
                .map_err(|e| MediaError::Read(e.to_string())),
            // Archive entries decompress as a stream anyway, so read fully
            // and truncate.
            Source::Archive(_) => {
                let (mut bytes, _) = self.read_all(path).await?;
                bytes.truncate(n);
                Ok(bytes)
            }
        }
    }
}

/// Shared load orchestrator. Cheap to clone.
#[derive(Clone)]
pub struct Pipeline {
    /// Per-window navigation generations. A window's bump cancels only its
    /// own in-flight loads (see [`Pipeline::bump_generation_for`]).
    generations: Arc<std::sync::Mutex<HashMap<window::Id, Arc<AtomicU64>>>>,
    /// Generation scope for jobs that belong to no window (store re-mints and
    /// decodes surfacing after their window closed). Nothing bumps it, so a
    /// window-less job is never cancelled by any window's navigation.
    shared_scope: window::Id,
    /// Separate generation for background thumbnails, bumped when the cursor
    /// jumps so stale filmstrip work yields to the new neighborhood.
    thumb_generation: Arc<AtomicU64>,
    current_lane: Arc<Semaphore>,
    /// Swapped whole when `prefetch_parallelism` changes: loads already
    /// holding old permits finish under the old cap, new loads queue on the
    /// new one. Cloned pipelines share the cell.
    prefetch_lane: Arc<std::sync::Mutex<Arc<Semaphore>>>,
    thumb_lane: Arc<Semaphore>,
    urgent_thumb_lane: Arc<Semaphore>,
    /// Persistent thumbnail store, `None` when disabled by build or
    /// config. Swappable at runtime (settings toggle).
    disk: Arc<std::sync::RwLock<Option<DiskThumbs>>>,
    /// Resolved decode RAM budget in bytes, updated by live config edits.
    ram_budget: Arc<AtomicU64>,
}

impl Pipeline {
    pub fn new(disk: Option<DiskThumbs>) -> Self {
        let prefetch_permits = crate::config::PrefetchParallelism::default().resolve();
        Self {
            generations: Arc::new(std::sync::Mutex::new(HashMap::new())),
            shared_scope: window::Id::unique(),
            thumb_generation: Arc::new(AtomicU64::new(0)),
            current_lane: Arc::new(Semaphore::new(2)),
            prefetch_lane: Arc::new(std::sync::Mutex::new(Arc::new(Semaphore::new(
                prefetch_permits,
            )))),
            thumb_lane: Arc::new(Semaphore::new(2)),
            // Bounded so a long key-hold can't flood the I/O pool.
            urgent_thumb_lane: Arc::new(Semaphore::new(8)),
            disk: Arc::new(std::sync::RwLock::new(disk)),
            ram_budget: Arc::new(AtomicU64::new(DecodeOpts::default().ram_budget)),
        }
    }

    /// The decode knobs for the current settings.
    pub fn decode_opts(&self) -> DecodeOpts {
        DecodeOpts {
            ram_budget: self.ram_budget.load(Ordering::Relaxed),
            ..DecodeOpts::default()
        }
    }

    /// Adopt a changed RAM budget (config edit), effective on the next decode.
    /// Adopt the configured prefetch decode cap (boot and config changes).
    /// Loads already holding old permits finish under the old cap.
    pub fn set_prefetch_parallelism(&self, parallelism: crate::config::PrefetchParallelism) {
        if let Ok(mut lane) = self.prefetch_lane.lock() {
            *lane = Arc::new(Semaphore::new(parallelism.resolve()));
        }
    }

    pub fn set_ram_budget(&self, bytes: u64) {
        self.ram_budget.store(bytes, Ordering::Relaxed);
    }

    /// The lane background thumbnails queue in, for the gallery to share.
    #[cfg(feature = "gallery")]
    pub fn thumb_lane(&self) -> Arc<Semaphore> {
        self.thumb_lane.clone()
    }

    /// A snapshot of the persistent thumbnail store, if enabled.
    pub fn disk(&self) -> Option<DiskThumbs> {
        self.disk.read().ok()?.clone()
    }

    /// Swap the persistent store in or out (settings toggle).
    #[cfg(feature = "disk-thumbs")]
    pub fn set_disk(&self, disk: Option<DiskThumbs>) {
        if let Ok(mut slot) = self.disk.write() {
            *slot = disk;
        }
    }

    /// The generation cell for `window`, created on first use.
    fn scope(&self, window: window::Id) -> Arc<AtomicU64> {
        self.generations
            .lock()
            .map(|mut scopes| scopes.entry(window).or_default().clone())
            .unwrap_or_default()
    }

    /// The generation of `window`'s most recent navigation.
    pub fn generation_for(&self, window: window::Id) -> u64 {
        self.scope(window).load(Ordering::SeqCst)
    }

    /// Mark a new navigation in `window`. Loads fired there for older
    /// generations become stale. Other windows' loads are untouched.
    pub fn bump_generation_for(&self, window: window::Id) -> u64 {
        self.scope(window).fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Forget a closed window's generation cell. The map otherwise grows by
    /// one entry per window for the life of the process. In-flight loads
    /// cloned the cell, so their staleness checks are unaffected.
    pub fn drop_scope(&self, window: window::Id) {
        if let Ok(mut scopes) = self.generations.lock() {
            scopes.remove(&window);
        }
    }

    /// The generation scope for jobs that belong to no window: store re-mints
    /// off the shared pump, and decodes that surface after their window closed.
    /// No window's bump touches it, so a window-less job is never cancelled by
    /// browsing in any window. Passed as the scope when running such jobs.
    pub fn shared_scope(&self) -> window::Id {
        self.shared_scope
    }

    /// The current background-thumbnail generation.
    pub fn thumb_generation(&self) -> u64 {
        self.thumb_generation.load(Ordering::SeqCst)
    }

    /// Mark a cursor jump. Background thumbnails fired for older generations
    /// bail at the lane so the new neighborhood loads first.
    pub fn bump_thumb_generation(&self) -> u64 {
        self.thumb_generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Load and decode `path` for `window`. Returns [`MediaError::Cancelled`]
    /// if a newer generation in the same window supersedes this load before
    /// it finishes decoding.
    pub fn load_for(
        &self,
        window: window::Id,
        source: Source,
        path: PathBuf,
        opts: DecodeOpts,
        lane: Lane,
        generation: u64,
    ) -> impl Future<Output = Result<DecodedMedia, MediaError>> + Send + 'static {
        let live = self.scope(window);
        let semaphore = match lane {
            Lane::Current => self.current_lane.clone(),
            Lane::Prefetch => self
                .prefetch_lane
                .lock()
                .map(|lane| lane.clone())
                .unwrap_or_else(|_| Arc::new(Semaphore::new(2))),
        };

        let disk = self.disk();

        async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|_| MediaError::Cancelled)?;
            if live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }

            // Async read: a stalled read parks here without occupying
            // a decode worker or blocking thread.
            let (bytes, stamp) = source.read_all(&path).await?;
            if live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }

            let saved = Saved::new(disk, &source, &path, stamp);
            let background = matches!(lane, Lane::Prefetch);
            let media = tokio::task::spawn_blocking(move || {
                let decode = || {
                    if opts.refuse_partial && jpeg_is_cut_short(&bytes) {
                        return Err(MediaError::Decode("the file is not complete".into()));
                    }
                    let magic = &bytes[..bytes.len().min(16)];
                    let format = registry::global()
                        .find(&path, magic)
                        .ok_or(MediaError::Unsupported)?;
                    let media = format.decode(&bytes, &opts)?;

                    // Decodes produce a thumbnail nearly for free. Persist it
                    // so the next session opens this folder warm.
                    let thumb = match &media {
                        DecodedMedia::Static(img) => img.thumbnail.as_ref(),
                        DecodedMedia::Animated(anim) => anim.thumbnail.as_ref(),
                    };
                    if let (Some(saved), Some(thumb)) = (&saved, thumb) {
                        saved.store(thumb);
                    }
                    Ok::<_, MediaError>(media)
                };
                // A neighbor's decode always yields to the foreground.
                if background {
                    crate::platform::run_below_normal(decode)
                } else {
                    decode()
                }
            })
            .await
            .map_err(|e| MediaError::Decode(e.to_string()))??;

            if live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }
            Ok(media)
        }
    }
}

/// Whether `bytes` is a JPEG that stops before its end marker. The decoder
/// fills what is missing with grey and reports no error. The search starts at
/// the image data, since an embedded preview has an end marker of its own.
/// Marker layout: ITU-T T.81, annex B.
fn jpeg_is_cut_short(bytes: &[u8]) -> bool {
    const START_OF_SCAN: u8 = 0xDA;
    let Some(mut rest) = bytes.strip_prefix(&[0xFF, 0xD8]) else {
        return false;
    };
    loop {
        // Any number of fill bytes may come before a marker.
        while let [0xFF, 0xFF, ..] = rest {
            rest = &rest[1..];
        }
        let [0xFF, marker, high, low, ..] = *rest else {
            // Zeros where a marker belongs are space the writer has set aside.
            // Anything else is the decoder's to judge.
            return rest.len() < 4 || rest[0] == 0;
        };
        let end = 2 + usize::from(u16::from_be_bytes([high, low]));
        let Some(next) = rest.get(end..) else {
            return true;
        };
        rest = next;
        if marker == START_OF_SCAN {
            return !rest.windows(2).rev().any(|pair| pair == [0xFF, 0xD9]);
        }
    }
}

/// A globally-unique key for an image's in-memory thumbnail, shared across all
/// windows: its full disk path, or the archive path joined with the entry.
/// Two windows on the same image share one thumbnail, and same-named entries in
/// different archives never collide. For a filesystem image the key is its path.
pub fn thumb_key(source: &Source, path: &Path) -> PathBuf {
    let (container, entry) = cache_key(source, path);
    container.join(entry)
}

/// The (container, entry-name) pair identifying a file in the disk
/// thumbnail cache: its folder + file name on disk, or the archive path +
/// full entry name inside an archive.
pub fn cache_key(source: &Source, path: &Path) -> (PathBuf, OsString) {
    match source {
        Source::Fs => (
            path.parent().unwrap_or(Path::new("")).to_path_buf(),
            path.file_name().unwrap_or_default().to_owned(),
        ),
        Source::Archive(index) => (index.archive_path.clone(), path.as_os_str().to_owned()),
    }
}

/// How soon a thumbnail is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbUrgency {
    /// Placeholder for the image on screen right now: skips the queue and
    /// only tries the cheap EXIF prefix probe (the full decode is already
    /// racing on the current lane).
    Urgent,
    /// Filmstrip/background work: queued on the thumb lane, and falls back
    /// to a full decode when there's no embedded preview.
    Background,
}

impl Pipeline {
    /// Produce a thumbnail for `path`. An urgent thumbnail (the current view's
    /// blur) always runs. A background one fired before `generation` bails at
    /// the lane, so a cursor jump reprioritizes the filmstrip.
    pub fn load_thumb(
        &self,
        source: Source,
        path: PathBuf,
        urgency: ThumbUrgency,
        generation: u64,
        cheap_only: bool,
        renews: bool,
    ) -> impl Future<Output = Result<ThumbData, MediaError>> + Send + 'static {
        let semaphore = match urgency {
            ThumbUrgency::Urgent => self.urgent_thumb_lane.clone(),
            ThumbUrgency::Background => self.thumb_lane.clone(),
        };
        let live = self.thumb_generation.clone();
        let disk = self.disk();

        async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|_| MediaError::Cancelled)?;
            // A background thumbnail from a stale neighborhood yields its lane.
            if urgency == ThumbUrgency::Background && live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }

            // Fastest path: a thumbnail persisted by an earlier session.
            let (saved, hit) = look_up(disk, &source, &path, renews).await;
            if let Some(thumb) = hit {
                return Ok(thumb);
            }

            // Cheap path: embedded EXIF preview from the file prefix.
            let prefix = source.read_start(&path, thumbs::PREFIX_LEN).await?;
            // The prefix read has latency on slow storage. Bail if a jump
            // happened during it rather than hold the lane through the decode.
            if urgency == ThumbUrgency::Background && live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }
            let from_prefix =
                tokio::task::spawn_blocking(move || thumbs::thumb_from_prefix(&prefix))
                    .await
                    .map_err(|e| MediaError::Decode(e.to_string()))?;
            if let Some(thumb) = from_prefix {
                return Ok(persist(saved, thumb).await);
            }
            // An in-flight full decode will derive this thumbnail. Keep the
            // slot and skip the redundant decode below.
            if cheap_only {
                return Err(MediaError::Cancelled);
            }
            if urgency == ThumbUrgency::Urgent {
                return Err(MediaError::Unsupported);
            }

            // Background fallback: a registry decode capped at thumb size,
            // so every supported format gets filmstrip thumbnails.
            let (bytes, _) = source.read_all(&path).await?;
            // A full read on slow storage is the costly part. Bail if the
            // cursor jumped away while it was in flight.
            if live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }
            let thumb = tokio::task::spawn_blocking(move || {
                let magic = &bytes[..bytes.len().min(16)];
                let format = registry::global()
                    .find(&path, magic)
                    .ok_or(MediaError::Unsupported)?;
                let opts = DecodeOpts {
                    max_dimension: super::THUMB_DIM,
                    // A thumbnail wants the plain cap, never a full-size keep.
                    intent: DecodeIntent::Thumbnail,
                    ..DecodeOpts::default()
                };
                match format.decode(&bytes, &opts)? {
                    DecodedMedia::Static(img) => Ok(ThumbData {
                        width: img.width,
                        height: img.height,
                        pixels: img.pixels,
                        original_size: img.original_size,
                    }),
                    DecodedMedia::Animated(anim) => Ok(match &anim.thumbnail {
                        Some(t) => ThumbData {
                            width: t.width,
                            height: t.height,
                            pixels: t.pixels.clone(),
                            original_size: t.original_size,
                        },
                        // Already thumbnail-sized: first frame as-is.
                        None => ThumbData {
                            width: anim.width,
                            height: anim.height,
                            pixels: super::animation::first_frame_rgba(&anim),
                            original_size: (anim.width, anim.height),
                        },
                    }),
                }
            })
            .await
            .map_err(|e| MediaError::Decode(e.to_string()))??;
            Ok(persist(saved, thumb).await)
        }
    }

    /// Produce a thumbnail for a video by grabbing its first frame. Shares the
    /// thumbnail lane and generation with [`load_thumb`], so a video queues and
    /// cancels like an image rather than running unthrottled.
    pub fn load_video_thumb(
        &self,
        path: PathBuf,
        urgency: ThumbUrgency,
        generation: u64,
        renews: bool,
    ) -> impl Future<Output = Result<ThumbData, MediaError>> + Send + 'static {
        let semaphore = match urgency {
            ThumbUrgency::Urgent => self.urgent_thumb_lane.clone(),
            ThumbUrgency::Background => self.thumb_lane.clone(),
        };
        let live = self.thumb_generation.clone();
        let disk = self.disk();

        async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|_| MediaError::Cancelled)?;
            if urgency == ThumbUrgency::Background && live.load(Ordering::SeqCst) != generation {
                return Err(MediaError::Cancelled);
            }

            // Fastest path: a thumbnail persisted by an earlier session.
            let (saved, hit) = look_up(disk, &Source::Fs, &path, renews).await;
            match hit {
                Some(thumb) => Ok(thumb),
                None => grab_video_thumb(path, saved).await,
            }
        }
    }

    /// Make sure a background thumbnail for `path` is on disk, without
    /// reading back one that already is.
    pub fn prepare_thumb(
        &self,
        source: Source,
        path: PathBuf,
        generation: u64,
    ) -> impl Future<Output = Result<(), MediaError>> + Send + 'static {
        let pipeline = self.clone();

        async move {
            // Queue like a load, so a jump cancels the checks still waiting.
            let permit = pipeline
                .thumb_lane
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| MediaError::Cancelled)?;
            if pipeline.thumb_generation() != generation {
                return Err(MediaError::Cancelled);
            }
            if let Some(disk) = pipeline.disk() {
                let (source, path) = (source.clone(), path.clone());
                let on_disk = tokio::task::spawn_blocking(move || {
                    let (container, name) = cache_key(&source, &path);
                    let stamp = source.stamp(&path);
                    stamp.is_some_and(|stamp| disk.refresh(&container, &name, stamp))
                })
                .await
                .unwrap_or(false);
                if on_disk {
                    return Ok(());
                }
            }
            // The load below takes its own turn.
            drop(permit);
            let urgency = ThumbUrgency::Background;
            if crate::video::is_video(&path) {
                pipeline
                    .load_video_thumb(path, urgency, generation, false)
                    .await?;
            } else {
                pipeline
                    .load_thumb(source, path, urgency, generation, false, false)
                    .await?;
            }
            Ok(())
        }
    }

    /// Produce a video thumbnail from an already-extracted `file`, cached and
    /// persisted under `source`/`entry`. An archive video has no real path of
    /// its own, so its first open writes this temp file and the first frame is
    /// grabbed from there, keyed by the entry like every other archive thumb.
    /// A re-open hits the persisted copy instead of decoding again.
    pub fn load_video_thumb_from_file(
        &self,
        file: PathBuf,
        source: Source,
        entry: PathBuf,
    ) -> impl Future<Output = Result<ThumbData, MediaError>> + Send + 'static {
        let disk = self.disk();

        async move {
            // Fastest path: a thumbnail persisted by an earlier open.
            let (saved, hit) = look_up(disk, &source, &entry, false).await;
            match hit {
                Some(thumb) => Ok(thumb),
                None => grab_video_thumb(file, saved).await,
            }
        }
    }
}

/// Read curated EXIF fields for the info panel from the file prefix.
pub async fn load_info(source: Source, path: PathBuf) -> Vec<(exif::Tag, String)> {
    let Ok(prefix) = source.read_start(&path, thumbs::PREFIX_LEN).await else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || super::info::exif_fields(&prefix))
        .await
        .unwrap_or_default()
}

/// Where the thumbnail of one version of a file is saved.
#[derive(Clone)]
struct Saved {
    disk: DiskThumbs,
    container: PathBuf,
    name: OsString,
    stamp: Stamp,
}

impl Saved {
    /// The stamp has to be from before the file was read. One that changes
    /// while it's read then won't match its thumbnail.
    fn new(
        disk: Option<DiskThumbs>,
        source: &Source,
        path: &Path,
        stamp: Option<Stamp>,
    ) -> Option<Self> {
        let (container, name) = cache_key(source, path);
        Some(Self {
            disk: disk?,
            container,
            name,
            stamp: stamp?,
        })
    }

    fn load(&self) -> Option<ThumbData> {
        self.disk.load(&self.container, &self.name, self.stamp)
    }

    fn store(&self, thumb: &ThumbData) {
        self.disk
            .store(&self.container, &self.name, self.stamp, thumb);
    }
}

/// Where a file's thumbnail is saved, and the thumbnail if there is one and it
/// isn't being renewed. Shared by every thumbnail loader.
async fn look_up(
    disk: Option<DiskThumbs>,
    source: &Source,
    path: &Path,
    renews: bool,
) -> (Option<Saved>, Option<ThumbData>) {
    if disk.is_none() {
        return (None, None);
    }
    let (source, path) = (source.clone(), path.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let saved = Saved::new(disk, &source, &path, source.stamp(&path));
        let hit = saved.as_ref().filter(|_| !renews).and_then(Saved::load);
        (saved, hit)
    })
    .await
    .unwrap_or_default()
}

/// Grab a video file's first frame as its thumbnail and persist it.
async fn grab_video_thumb(file: PathBuf, saved: Option<Saved>) -> Result<ThumbData, MediaError> {
    let thumb = tokio::task::spawn_blocking(move || {
        crate::video::first_frame_thumb(&file, super::THUMB_DIM)
    })
    .await
    .map_err(|e| MediaError::Decode(e.to_string()))??;
    Ok(persist(saved, thumb).await)
}

/// Write a thumbnail to the persistent store, off-thread.
async fn persist(saved: Option<Saved>, thumb: ThumbData) -> ThumbData {
    let Some(saved) = saved else {
        return thumb;
    };
    let copy = thumb.clone();
    let _ = tokio::task::spawn_blocking(move || saved.store(&copy)).await;
    thumb
}

/// Read up to `n` bytes from the start of a file.
async fn read_prefix(path: &Path, n: usize) -> std::io::Result<Vec<u8>> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut buf = vec![0u8; n];
    let mut filled = 0;
    loop {
        let read = file.read(&mut buf[filled..]).await?;
        if read == 0 {
            break;
        }
        filled += read;
        if filled == n {
            break;
        }
    }
    buf.truncate(filled);
    Ok(buf)
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tempfile::TempDir;

    fn write_png(dir: &TempDir, name: &str, w: u32, h: u32) -> PathBuf {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, out.into_inner()).unwrap();
        path
    }

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let gradient = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 5) as u8, (x * y) as u8])
        });
        let mut out = Cursor::new(Vec::new());
        gradient
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_jpeg_cut_anywhere_is_not_complete() {
        let whole = jpeg(64, 48);
        assert!(!jpeg_is_cut_short(&whole));
        for cut in (2..whole.len()).step_by(37).chain([whole.len() - 1]) {
            assert!(jpeg_is_cut_short(&whole[..cut]), "cut at {cut}");
        }
        // Space set aside first and filled in later.
        let mut reserved = whole.clone();
        reserved[whole.len() / 2..].fill(0);
        assert!(jpeg_is_cut_short(&reserved));
    }

    #[test]
    fn an_embedded_preview_does_not_complete_a_jpeg() {
        let preview = jpeg(8, 8);
        let mut whole = vec![0xFF, 0xD8, 0xFF, 0xE1];
        whole.extend(u16::try_from(preview.len() + 2).unwrap().to_be_bytes());
        whole.extend(&preview);
        whole.extend(&jpeg(64, 48)[2..]);
        assert!(!jpeg_is_cut_short(&whole));
        assert!(jpeg_is_cut_short(&whole[..whole.len() - 40]));
    }

    #[test]
    fn data_after_the_end_and_other_formats_pass() {
        let mut trailing = jpeg(16, 16);
        trailing.extend([1, 2, 3]);
        assert!(!jpeg_is_cut_short(&trailing));
        assert!(!jpeg_is_cut_short(b"\x89PNG\r\n\x1a\n"));
        assert!(!jpeg_is_cut_short(&[]));
    }

    #[tokio::test]
    async fn only_a_changed_file_is_refused_for_being_cut_short() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.jpg");
        let whole = jpeg(64, 48);
        std::fs::write(&path, &whole[..whole.len() - 40]).unwrap();
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        for refuse_partial in [false, true] {
            let opts = DecodeOpts {
                refuse_partial,
                ..DecodeOpts::default()
            };
            let load = pipeline.load_for(
                window,
                Source::Fs,
                path.clone(),
                opts,
                Lane::Current,
                pipeline.generation_for(window),
            );
            assert_eq!(load.await.is_err(), refuse_partial);
        }
    }

    #[tokio::test]
    async fn load_decodes_a_png_from_disk() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        let generation = pipeline.generation_for(window);

        let media = pipeline
            .load_for(
                window,
                Source::Fs,
                path,
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await
            .unwrap();
        let DecodedMedia::Static(img) = media else {
            panic!("expected static media");
        };
        assert_eq!((img.width, img.height), (4, 2));
    }

    #[tokio::test]
    async fn stale_generation_is_cancelled_before_read() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        let generation = pipeline.generation_for(window);

        // Supersede the load before it runs.
        pipeline.bump_generation_for(window);

        let result = pipeline
            .load_for(
                window,
                Source::Fs,
                path,
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await;
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn queued_load_cancels_when_superseded_while_waiting() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        let generation = pipeline.generation_for(window);

        // Hold every permit so the load parks at the semaphore.
        let held: Vec<_> = (0..2)
            .map(|_| pipeline.current_lane.clone().try_acquire_owned().unwrap())
            .collect();

        let task = tokio::spawn(pipeline.load_for(
            window,
            Source::Fs,
            path,
            DecodeOpts::default(),
            Lane::Current,
            generation,
        ));

        pipeline.bump_generation_for(window);
        drop(held);

        let result = task.await.unwrap();
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn another_windows_bump_leaves_an_in_flight_load_alone() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let mine = window::Id::unique();
        let other = window::Id::unique();
        let generation = pipeline.generation_for(mine);

        // Park the load at the lane, bump the other window, then release.
        let held: Vec<_> = (0..2)
            .map(|_| pipeline.current_lane.clone().try_acquire_owned().unwrap())
            .collect();
        let task = tokio::spawn(pipeline.load_for(
            mine,
            Source::Fs,
            path,
            DecodeOpts::default(),
            Lane::Current,
            generation,
        ));
        pipeline.bump_generation_for(other);
        drop(held);

        let media = task
            .await
            .unwrap()
            .expect("another window's bump must not cancel this load");
        assert!(matches!(media, DecodedMedia::Static(_)));
    }

    #[tokio::test]
    async fn a_windows_own_bump_cancels_its_stale_load() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let mine = window::Id::unique();
        let generation = pipeline.generation_for(mine);
        pipeline.bump_generation_for(mine);
        let result = pipeline
            .load_for(
                mine,
                Source::Fs,
                path,
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await;
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn a_shared_scope_bump_leaves_window_loads_alone() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let mine = window::Id::unique();
        let generation = pipeline.generation_for(mine);
        pipeline.bump_generation_for(pipeline.shared_scope());
        let result = pipeline
            .load_for(
                mine,
                Source::Fs,
                path,
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn a_shared_scope_load_survives_a_window_bump() {
        // Window-less store jobs (a re-mint off the shared pump, or a decode
        // that outlived its window) run under the shared scope. No window's
        // bump reaches it, so browsing elsewhere never cancels one.
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let shared = pipeline.shared_scope();
        let other = window::Id::unique();
        let generation = pipeline.generation_for(shared);

        // Park the load at the lane, bump an unrelated window, then release.
        let held: Vec<_> = (0..2)
            .map(|_| pipeline.current_lane.clone().try_acquire_owned().unwrap())
            .collect();
        let task = tokio::spawn(pipeline.load_for(
            shared,
            Source::Fs,
            path,
            DecodeOpts::default(),
            Lane::Current,
            generation,
        ));
        pipeline.bump_generation_for(other);
        drop(held);

        let media = task
            .await
            .unwrap()
            .expect("a window's bump must not cancel a shared-scope load");
        assert!(matches!(media, DecodedMedia::Static(_)));
    }

    #[tokio::test]
    async fn urgent_thumb_fails_fast_without_embedded_preview() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        let result = pipeline
            .load_thumb(Source::Fs, path, ThumbUrgency::Urgent, 0, false, false)
            .await;
        assert!(matches!(result, Err(MediaError::Unsupported)));
    }

    #[tokio::test]
    async fn a_stale_background_thumb_bails_at_the_lane() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 600, 300);
        let pipeline = Pipeline::new(None);
        let stale = pipeline.thumb_generation();
        pipeline.bump_thumb_generation();
        let result = pipeline
            .load_thumb(
                Source::Fs,
                path,
                ThumbUrgency::Background,
                stale,
                false,
                false,
            )
            .await;
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn a_stale_background_video_thumb_bails_at_the_lane() {
        let pipeline = Pipeline::new(None);
        let stale = pipeline.thumb_generation();
        pipeline.bump_thumb_generation();
        // Bails on the generation before reaching FFmpeg, so the path need
        // not exist.
        let result = pipeline
            .load_video_thumb("nope.mp4".into(), ThumbUrgency::Background, stale, false)
            .await;
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn an_urgent_thumb_ignores_the_generation() {
        let dir = TempDir::new().unwrap();
        // 4x2 has no embedded preview, so an urgent thumb fails fast rather
        // than bailing as cancelled, proving the generation isn't checked.
        let path = write_png(&dir, "a.png", 4, 2);
        let pipeline = Pipeline::new(None);
        pipeline.bump_thumb_generation();
        let result = pipeline
            .load_thumb(Source::Fs, path, ThumbUrgency::Urgent, 0, false, false)
            .await;
        assert!(matches!(result, Err(MediaError::Unsupported)));
    }

    #[tokio::test]
    async fn background_thumb_falls_back_to_full_decode() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 600, 300);
        let pipeline = Pipeline::new(None);
        let thumb = pipeline
            .load_thumb(Source::Fs, path, ThumbUrgency::Background, 0, false, false)
            .await
            .expect("fallback should produce a thumbnail");
        assert_eq!(thumb.original_size, (600, 300));
    }

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn preparing_a_thumb_stores_it_until_the_file_changes() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 600, 300);
        let disk = DiskThumbs::at(dir.path().join("thumbs"));
        let pipeline = Pipeline::new(Some(disk.clone()));
        let prepare = || pipeline.prepare_thumb(Source::Fs, path.clone(), 0);
        prepare().await.unwrap();
        let (container, name) = cache_key(&Source::Fs, &path);
        let load = || disk.load(&container, &name, Source::Fs.stamp(&path)?);
        assert_eq!(load().unwrap().original_size, (600, 300));

        // Unreadable now, but with the length and date it had.
        let date = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, vec![0; std::fs::read(&path).unwrap().len()]).unwrap();
        assert!(load().is_none());
        assert!(prepare().await.is_err());
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(date).unwrap();
        prepare().await.expect("the source is not read again");
    }

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn a_stale_preparation_never_asks_the_disk() {
        let dir = TempDir::new().unwrap();
        let path = write_png(&dir, "a.png", 600, 300);
        let disk = DiskThumbs::at(dir.path().join("thumbs"));
        let pipeline = Pipeline::new(Some(disk));
        let prepare = || pipeline.prepare_thumb(Source::Fs, path.clone(), 0);
        prepare().await.unwrap();

        // The saved copy would answer at once, but the job waits its turn.
        let held: Vec<_> = (0..2)
            .map(|_| pipeline.thumb_lane.clone().try_acquire_owned().unwrap())
            .collect();
        let queued = tokio::spawn(prepare());
        tokio::task::yield_now().await;
        pipeline.bump_thumb_generation();
        drop(held);
        assert!(matches!(queued.await.unwrap(), Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn a_cheap_only_thumb_keeps_its_slot_instead_of_decoding() {
        let dir = TempDir::new().unwrap();
        // No embedded preview and no disk store: the cheap lookups miss, and
        // the in-flight full decode owns the fallback.
        let path = write_png(&dir, "a.png", 600, 300);
        let pipeline = Pipeline::new(None);
        let result = pipeline
            .load_thumb(Source::Fs, path, ThumbUrgency::Background, 0, true, false)
            .await;
        assert!(matches!(result, Err(MediaError::Cancelled)));
    }

    #[tokio::test]
    async fn background_thumb_handles_animated_files() {
        let dir = TempDir::new().unwrap();
        // A small 2-frame GIF (below thumb size, so the first frame
        // becomes the thumbnail directly).
        let mut bytes = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut bytes, 4, 4, &[]).unwrap();
            for shade in [10u8, 200] {
                let mut pixels = [shade; 4 * 4 * 4].to_vec();
                pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                encoder
                    .write_frame(&gif::Frame::from_rgba(4, 4, &mut pixels))
                    .unwrap();
            }
        }
        let path = dir.path().join("anim.gif");
        std::fs::write(&path, &bytes).unwrap();

        let pipeline = Pipeline::new(None);
        let thumb = pipeline
            .load_thumb(Source::Fs, path, ThumbUrgency::Background, 0, false, false)
            .await
            .expect("animated fallback should produce a thumbnail");
        assert_eq!(thumb.original_size, (4, 4));
        assert_eq!((thumb.width, thumb.height), (4, 4));
    }

    #[tokio::test]
    async fn missing_file_is_a_read_error() {
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        let generation = pipeline.generation_for(window);
        let result = pipeline
            .load_for(
                window,
                Source::Fs,
                PathBuf::from("definitely/not/here.png"),
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await;
        assert!(matches!(result, Err(MediaError::Read(_))));
    }

    #[tokio::test]
    async fn unsupported_bytes_are_an_unsupported_error() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("notes.xyz");
        std::fs::write(&path, b"this is not an image at all").unwrap();
        let pipeline = Pipeline::new(None);
        let window = window::Id::unique();
        let generation = pipeline.generation_for(window);
        let result = pipeline
            .load_for(
                window,
                Source::Fs,
                path,
                DecodeOpts::default(),
                Lane::Current,
                generation,
            )
            .await;
        assert!(matches!(result, Err(MediaError::Unsupported)));
    }

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn a_renewed_thumb_ignores_a_saved_one_that_looks_current() {
        let dir = tempfile::tempdir().unwrap();
        let saved = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        // Both versions have the same length and date.
        let date = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30);
        let save = |width, height| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(width, height)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            let mut bytes = bytes.into_inner();
            bytes.resize(4096, 0);
            std::fs::write(&path, bytes).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(date).unwrap();
        };
        let pipeline = Pipeline::new(Some(DiskThumbs::at(saved.path().to_path_buf())));
        let size = async |renews| {
            let (path, urgency) = (path.clone(), ThumbUrgency::Background);
            let load = pipeline.load_thumb(Source::Fs, path, urgency, 0, false, renews);
            load.await.unwrap().original_size
        };
        save(8, 8);
        assert_eq!(size(false).await, (8, 8));
        save(6, 4);
        assert_eq!(size(false).await, (8, 8));
        assert_eq!(size(true).await, (6, 4));
        assert_eq!(size(false).await, (6, 4));
    }
}
