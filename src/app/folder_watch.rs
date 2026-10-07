//! Start watching before scanning, retaining changes until the viewer subscribes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use notify::{RecursiveMode, Watcher};

#[derive(Debug)]
pub(crate) struct FolderWatch {
    id: u64,
    pub metadata: Arc<crate::nav::metadata::MetadataCache>,
    pub dir: PathBuf,
    _watcher: Mutex<notify::RecommendedWatcher>,
    receiver: Mutex<Option<tokio::sync::mpsc::Receiver<()>>>,
}

impl FolderWatch {
    /// Called on the scan worker, before reading the directory.
    pub fn new(dir: PathBuf) -> Option<Arc<Self>> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let metadata = Arc::new(crate::nav::metadata::MetadataCache::default());
        let changed_metadata = metadata.clone();
        let watched_dir = std::path::absolute(&dir).ok()?;
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if invalidate_metadata(&changed_metadata, &watched_dir, event) {
                    let _ = tx.try_send(());
                }
            })
            .ok()?;
        watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
        Some(Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            dir,
            metadata,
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

/// Keep invalidation independent of the bounded wakeup channel: every filename
/// matters even when the UI already has a refresh queued.
fn invalidate_metadata(
    cache: &crate::nav::metadata::MetadataCache,
    dir: &std::path::Path,
    event: notify::Result<notify::Event>,
) -> bool {
    let Ok(event) = event else {
        cache.disable();
        return true;
    };
    if event.kind.is_access() && !event.need_rescan() {
        return false;
    }
    let precise = !event.need_rescan()
        && !matches!(
            event.kind,
            notify::EventKind::Any | notify::EventKind::Other
        )
        && !event.paths.is_empty()
        && event
            .paths
            .iter()
            .all(|path| path.parent() == Some(dir) && !may_be_short_name(path));
    cache.invalidate(precise.then(|| event.paths.iter().filter_map(|path| path.file_name())));
    true
}

fn may_be_short_name(_path: &std::path::Path) -> bool {
    // Windows can report an 8.3 alias instead of the name in our listing.
    // Conservatively refresh all values rather than resolve aliases in the callback.
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        _path
            .file_name()
            .is_some_and(|name| name.encode_wide().any(|c| c == b'~' as u16))
    }
    #[cfg(not(windows))]
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{Flag, ModifyKind, RenameMode};
    use notify::{Event, EventKind};

    #[test]
    fn precise_events_invalidate_both_rename_paths_but_keep_unaffected_values() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        let c = dir.path().join("c.png");
        std::fs::write(&a, [0]).unwrap();
        std::fs::write(&b, [0]).unwrap();
        let cache = crate::nav::metadata::MetadataCache::default();
        cache.read(vec![a.clone(), b.clone()], false);
        std::fs::rename(&a, &c).unwrap();
        std::fs::write(&c, [0; 2]).unwrap();
        // Deliberately withhold b's event to verify a targeted invalidation.
        std::fs::write(&b, [0; 3]).unwrap();
        assert!(invalidate_metadata(
            &cache,
            dir.path(),
            Ok(
                Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
                    .add_path(a.clone())
                    .add_path(c.clone())
            ),
        ));
        let values = cache.read(vec![b.clone(), c], false);
        assert_eq!(values[0].size, 1);
        assert_eq!(values[1].size, 2);
        std::fs::write(&a, [0; 4]).unwrap();
        assert_eq!(cache.read(vec![a], false)[0].size, 4);
        invalidate_metadata(&cache, dir.path(), Ok(Event::new(EventKind::Any)));
        assert_eq!(cache.read(vec![b], false)[0].size, 3);
    }

    #[test]
    fn overflow_unknown_paths_and_errors_do_not_reuse_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        let cache = crate::nav::metadata::MetadataCache::default();
        let events = [
            Ok(Event::new(EventKind::Modify(ModifyKind::Any)).set_flag(Flag::Rescan)),
            Ok(Event::new(EventKind::Modify(ModifyKind::Any))),
            Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(dir.path().to_path_buf())),
            Err(notify::Error::generic("watch failed")),
        ];
        std::fs::write(&path, []).unwrap();
        cache.read(vec![path.clone()], false);
        for (i, event) in events.into_iter().enumerate() {
            std::fs::write(&path, vec![0; i + 1]).unwrap();
            assert!(invalidate_metadata(&cache, dir.path(), event));
            assert_eq!(
                cache.read(vec![path.clone()], false)[0].size,
                (i + 1) as u64
            );
        }
    }
}
