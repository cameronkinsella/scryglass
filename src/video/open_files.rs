//! Which files FFmpeg has open. Windows can't delete or rename them until it
//! lets go, which is a moment after playback stops.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

struct Reader {
    id: u64,
    path: PathBuf,
    stopping: Arc<AtomicBool>,
}

static READERS: Mutex<Vec<Reader>> = Mutex::new(Vec::new());
static CLOSED: Condvar = Condvar::new();

/// Marks a file as open until dropped. Must outlive FFmpeg's own handle.
pub struct OpenFile(u64);

impl OpenFile {
    /// `stopping` is set once the reader has been told to finish.
    pub fn new(path: &Path, stopping: Arc<AtomicBool>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = path.to_path_buf();
        let mut readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
        readers.push(Reader { id, path, stopping });
        Self(id)
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        let mut readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
        readers.retain(|reader| reader.id != self.0);
        CLOSED.notify_all();
    }
}

/// Block until every reader of `path` that is finishing has closed it. One that
/// is still playing, in another window say, is not waited for.
pub fn wait_until_closed(path: &Path) {
    let readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
    let _readers = CLOSED
        .wait_while(readers, |readers| {
            readers
                .iter()
                .any(|reader| reader.path == path && reader.stopping.load(Ordering::Relaxed))
        })
        .unwrap_or_else(PoisonError::into_inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &str, stopping: bool) -> OpenFile {
        OpenFile::new(Path::new(path), Arc::new(AtomicBool::new(stopping)))
    }

    #[test]
    fn waits_for_every_finishing_reader() {
        let (first, second) = (open("wait.mp4", true), open("wait.mp4", true));
        let (returned, early) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            wait_until_closed(Path::new("wait.mp4"));
            let _ = returned.send(());
        });
        drop(first);
        let quiet = std::time::Duration::from_millis(100);
        assert!(early.recv_timeout(quiet).is_err(), "one is still open");
        drop(second);
        waiter.join().unwrap();
    }

    #[test]
    fn ignores_files_still_playing_and_other_files() {
        let _playing = open("playing.mp4", false);
        let _other = open("other.mp4", true);
        wait_until_closed(Path::new("playing.mp4"));
    }
}
