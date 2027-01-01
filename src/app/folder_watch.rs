//! Start watching before scanning, retaining changes until the viewer subscribes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use notify::{RecursiveMode, Watcher};

/// Media files written, created or renamed in a folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Changes {
    pub files: HashSet<PathBuf>,
    /// The system dropped events, so any other file may have changed too.
    pub lost: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && !self.lost
    }

    pub fn extend(&mut self, more: &Self) {
        self.files.extend(more.files.iter().cloned());
        self.lost |= more.lost;
    }

    fn note(&mut self, event: &notify::Result<notify::Event>, folder: &std::path::Path) {
        match event {
            Ok(event) => {
                self.lost |= event.need_rescan();
                self.files
                    .extend(changed_names(event).map(|name| folder.join(name)));
            }
            Err(_) => self.lost = true,
        }
    }
}

#[derive(Debug)]
pub(crate) struct FolderWatch {
    id: u64,
    pub metadata: Arc<crate::nav::metadata::MetadataCache>,
    pub dir: PathBuf,
    /// What changed since [`Self::take_changed`].
    changed: Arc<Mutex<Changes>>,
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
        let changed = Arc::new(Mutex::new(Changes::default()));
        let (noted, folder) = (changed.clone(), dir.clone());
        let watched_dir = std::path::absolute(&dir).ok()?;
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(mut noted) = noted.lock() {
                    noted.note(&event, &folder);
                }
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
            changed,
            _watcher: Mutex::new(watcher),
            receiver: Mutex::new(Some(rx)),
        }))
    }

    pub fn take_receiver(&self) -> Option<tokio::sync::mpsc::Receiver<()>> {
        self.receiver.lock().ok()?.take()
    }

    pub fn take_changed(&self) -> Changes {
        self.changed
            .lock()
            .map(|mut changed| std::mem::take(&mut *changed))
            .unwrap_or_default()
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

/// The media files an event says were written, created or renamed.
fn changed_names(event: &notify::Event) -> impl Iterator<Item = &std::ffi::OsStr> {
    use notify::EventKind::{Access, Modify, Remove};
    use notify::event::ModifyKind::Metadata;
    let counts = !matches!(event.kind, Access(_) | Remove(_) | Modify(Metadata(_)));
    let paths = if counts { event.paths.as_slice() } else { &[] };
    paths
        .iter()
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(crate::config::AppConfig::is_supported_extension)
        })
        .filter_map(|path| path.file_name())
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
    fn only_written_media_files_count_as_changed() {
        use notify::event::{AccessKind, CreateKind, MetadataKind, RemoveKind};
        for (kind, name, counts) in [
            (EventKind::Modify(ModifyKind::Any), "a.png", true),
            (EventKind::Create(CreateKind::File), "a.jpg", true),
            (
                EventKind::Modify(ModifyKind::Name(RenameMode::To)),
                "holiday~1.png",
                true,
            ),
            (EventKind::Modify(ModifyKind::Any), "a.txt", false),
            (EventKind::Remove(RemoveKind::File), "a.png", false),
            (EventKind::Access(AccessKind::Any), "a.png", false),
            // Only its permissions or dates, not what it shows.
            (
                EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
                "a.png",
                false,
            ),
        ] {
            let event = Event::new(kind).add_path(PathBuf::from("folder").join(name));
            assert_eq!(
                changed_names(&event).count(),
                usize::from(counts),
                "{event:?}"
            );
        }
    }

    #[test]
    fn dropped_events_and_watcher_errors_count_as_lost() {
        let modified = || Event::new(EventKind::Modify(ModifyKind::Any)).add_path("a.png".into());
        for (event, lost) in [
            (Ok(modified()), false),
            (Ok(modified().set_flag(Flag::Rescan)), true),
            (
                Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)),
                true,
            ),
            (Err(notify::Error::generic("watch failed")), true),
        ] {
            let mut changes = Changes::default();
            changes.note(&event, std::path::Path::new("folder"));
            assert_eq!(changes.lost, lost, "{event:?}");
        }
    }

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
    fn only_reads_of_the_folder_leave_it_alone() {
        use notify::event::{AccessKind, RemoveKind};
        let cache = crate::nav::metadata::MetadataCache::default();
        let dir = std::path::Path::new("folder");
        for (kind, refreshes) in [
            (EventKind::Access(AccessKind::Any), false),
            (EventKind::Remove(RemoveKind::File), true),
            (EventKind::Modify(ModifyKind::Any), true),
        ] {
            let event = Event::new(kind).add_path(dir.join("a.png"));
            assert_eq!(invalidate_metadata(&cache, dir, Ok(event)), refreshes);
        }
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
