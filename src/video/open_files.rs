//! Which files FFmpeg has open. Windows can't delete or rename them until it
//! lets go, which is a moment after playback stops.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

struct Reader {
    id: u64,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    /// A thumbnail or a silent preview, which can be stopped at any time.
    can_stop: bool,
}

struct Files {
    readers: Vec<Reader>,
    /// Files about to be deleted or renamed.
    changing: Vec<PathBuf>,
}

static FILES: Mutex<Files> = Mutex::new(Files {
    readers: Vec::new(),
    changing: Vec::new(),
});
/// A reader closed its file, or a change finished.
static RELEASED: Condvar = Condvar::new();

fn files() -> MutexGuard<'static, Files> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Marks a file as open until dropped. Must outlive FFmpeg's own handle.
pub struct OpenFile {
    id: u64,
    stop: Arc<AtomicBool>,
}

impl OpenFile {
    /// Playback of `path`, which sets `stop` when it ends.
    pub fn playback(path: &Path, stop: Arc<AtomicBool>) -> Self {
        Self::register(files(), path, stop, false)
    }

    /// Silent playback of `path`, which also ends when the file is about to
    /// change. Never blocks.
    #[cfg(feature = "gallery")]
    pub fn preview(path: &Path, stop: Arc<AtomicBool>) -> Self {
        let files = files();
        if files.changing.iter().any(|p| p == path) {
            stop.store(true, Ordering::Relaxed);
        }
        Self::register(files, path, stop, true)
    }

    /// A thumbnail read of `path`, to give up on once [`stop`](Self::stop) is
    /// set. Blocks while the file is being changed.
    pub fn thumbnail(path: &Path) -> Self {
        let files = RELEASED
            .wait_while(files(), |files| files.changing.iter().any(|p| p == path))
            .unwrap_or_else(PoisonError::into_inner);
        Self::register(files, path, Arc::default(), true)
    }

    fn register(
        mut files: MutexGuard<'_, Files>,
        path: &Path,
        stop: Arc<AtomicBool>,
        can_stop: bool,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        files.readers.push(Reader {
            id,
            path: path.to_path_buf(),
            stop: stop.clone(),
            can_stop,
        });
        Self { id, stop }
    }

    pub fn stop(&self) -> &Arc<AtomicBool> {
        &self.stop
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        files().readers.retain(|reader| reader.id != self.id);
        RELEASED.notify_all();
    }
}

/// Keeps new thumbnails off a file until dropped.
pub struct Closed(PathBuf);

/// Stop the thumbnails and previews of `path`, then block until they and any
/// ended playback have closed it. A video still playing, in another window say,
/// is not waited for.
#[must_use = "thumbnails can open the file again once this is dropped"]
pub fn close(path: &Path) -> Closed {
    let mut files = files();
    files.changing.push(path.to_path_buf());
    for reader in &files.readers {
        if reader.can_stop && reader.path == path {
            reader.stop.store(true, Ordering::Relaxed);
        }
    }
    let _files = RELEASED
        .wait_while(files, |files| {
            files
                .readers
                .iter()
                .any(|reader| reader.path == path && reader.stop.load(Ordering::Relaxed))
        })
        .unwrap_or_else(PoisonError::into_inner);
    Closed(path.to_path_buf())
}

impl Drop for Closed {
    fn drop(&mut self) {
        let mut files = files();
        if let Some(index) = files.changing.iter().position(|path| *path == self.0) {
            files.changing.swap_remove(index);
        }
        drop(files);
        RELEASED.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use super::*;

    fn ended_playback(path: &str) -> OpenFile {
        OpenFile::playback(Path::new(path), Arc::new(AtomicBool::new(true)))
    }

    /// Run a blocking call on a thread, and report what it returns.
    fn start<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let (sender, receiver) = channel();
        std::thread::spawn(move || sender.send(call()));
        receiver
    }

    fn assert_blocked<T>(call: &Receiver<T>) {
        assert!(call.recv_timeout(Duration::from_millis(100)).is_err());
    }

    fn assert_returns<T>(call: &Receiver<T>) -> T {
        call.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn waits_for_every_ended_playback() {
        let (first, second) = (ended_playback("wait.mp4"), ended_playback("wait.mp4"));
        let closed = start(|| close(Path::new("wait.mp4")));
        drop(first);
        assert_blocked(&closed);
        drop(second);
        assert_returns(&closed);
    }

    #[test]
    fn ignores_files_still_playing_and_other_files() {
        let playing = OpenFile::playback(Path::new("playing.mp4"), Arc::default());
        let _other = ended_playback("other.mp4");
        assert_returns(&start(|| close(Path::new("playing.mp4"))));
        assert!(!playing.stop().load(Ordering::Relaxed));
    }

    #[test]
    fn stops_the_thumbnails_of_that_file_only() {
        let thumbnail = OpenFile::thumbnail(Path::new("thumb.mp4"));
        let other = OpenFile::thumbnail(Path::new("other-thumb.mp4"));
        let closed = start(|| close(Path::new("thumb.mp4")));
        assert_blocked(&closed);
        assert!(thumbnail.stop().load(Ordering::Relaxed));
        assert!(!other.stop().load(Ordering::Relaxed));
        drop(thumbnail);
        assert_returns(&closed);
    }

    #[cfg(feature = "gallery")]
    #[test]
    fn a_preview_ends_for_a_change_and_does_not_start_during_one() {
        let preview = OpenFile::preview(Path::new("hover.mp4"), Arc::default());
        assert!(!preview.stop().load(Ordering::Relaxed));
        let closed = start(|| close(Path::new("hover.mp4")));
        assert_blocked(&closed);
        assert!(preview.stop().load(Ordering::Relaxed));
        drop(preview);
        let closed = assert_returns(&closed);
        let during = OpenFile::preview(Path::new("hover.mp4"), Arc::default());
        assert!(during.stop().load(Ordering::Relaxed));
        drop(closed);
    }

    #[test]
    fn a_new_thumbnail_waits_for_the_change_to_finish() {
        let closed = close(Path::new("change.mp4"));
        let thumbnail = start(|| OpenFile::thumbnail(Path::new("change.mp4")));
        assert_blocked(&thumbnail);
        drop(closed);
        assert!(!assert_returns(&thumbnail).stop().load(Ordering::Relaxed));
    }
}
