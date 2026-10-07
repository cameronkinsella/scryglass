//! Start watching before scanning, retaining changes until the viewer subscribes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use notify::{RecursiveMode, Watcher};

#[derive(Debug)]
pub(crate) struct FolderWatch {
    id: u64,
    pub dir: PathBuf,
    _watcher: Mutex<notify::RecommendedWatcher>,
    receiver: Mutex<Option<tokio::sync::mpsc::Receiver<()>>>,
}

impl FolderWatch {
    /// Called on the scan worker, before reading the directory.
    pub fn new(dir: PathBuf) -> Option<Arc<Self>> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && !event.kind.is_access()
                {
                    let _ = tx.try_send(());
                }
            })
            .ok()?;
        watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
        Some(Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            dir,
            _watcher: Mutex::new(watcher),
            receiver: Mutex::new(Some(rx)),
        }))
    }

    pub fn take_receiver(&self) -> Option<tokio::sync::mpsc::Receiver<()>> {
        self.receiver.lock().ok()?.take()
    }
}

impl PartialEq for FolderWatch {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for FolderWatch {}
impl std::hash::Hash for FolderWatch {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
