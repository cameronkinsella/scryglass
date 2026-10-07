//! Watcher-invalidated metadata for manual filesystem sorting.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use super::FileMeta;

#[derive(Clone, Copy, Debug)]
struct Values {
    modified: Option<SystemTime>,
    size: u64,
    cacheable: bool,
}

#[derive(Debug, Default)]
struct State {
    generation: u64,
    disabled: bool,
    entries: HashMap<OsString, Values>,
}

/// One watched directory's date/size values. Never used without a live watcher.
#[derive(Debug, Default)]
pub(crate) struct MetadataCache(Mutex<State>);

impl MetadataCache {
    // TODO: Handle changes through hard links outside the watched directory.
    /// Invalidate before coalescing notifications, so a full wakeup channel
    /// cannot lose a changed filename. None means the notification was ambiguous.
    pub fn invalidate<'a>(&self, names: Option<impl Iterator<Item = &'a OsStr>>) {
        let mut state = self.0.lock().unwrap();
        state.generation = state.generation.wrapping_add(1);
        if let Some(names) = names {
            for name in names {
                state.entries.remove(name);
            }
        } else {
            state.entries.clear();
        }
    }

    /// A watcher error may mean future changes will not be reported.
    pub fn disable(&self) {
        let mut state = self.0.lock().unwrap();
        state.disabled = true;
        state.generation = state.generation.wrapping_add(1);
        state.entries.clear();
    }

    /// Called on the sort worker. Explicit sorts request fresh values; watched
    /// changes reuse entries not invalidated by notifications. No lock spans I/O.
    pub fn read(&self, files: Vec<PathBuf>, fresh: bool) -> Vec<FileMeta> {
        if fresh {
            self.invalidate(None::<std::iter::Empty<&OsStr>>);
        }
        self.read_with(files, |path| {
            let entry = std::fs::symlink_metadata(path).ok()?;
            let cacheable = entry.is_file();
            let metadata = if entry.file_type().is_symlink() {
                std::fs::metadata(path).ok()?
            } else {
                entry
            };
            Some(Values {
                modified: metadata.modified().ok(),
                size: metadata.len(),
                cacheable,
            })
        })
    }

    fn read_with(
        &self,
        files: Vec<PathBuf>,
        mut read: impl FnMut(&Path) -> Option<Values>,
    ) -> Vec<FileMeta> {
        let (generation, disabled, mut cached) = {
            let mut state = self.0.lock().unwrap();
            (
                state.generation,
                state.disabled,
                std::mem::take(&mut state.entries),
            )
        };
        let entries = files
            .into_iter()
            .map(|path| {
                let name = path.file_name().unwrap_or_default();
                let values = cached.get(name).copied().or_else(|| {
                    let values = read(&path)?;
                    if !disabled && values.cacheable {
                        cached.insert(name.to_owned(), values);
                    }
                    Some(values)
                });
                FileMeta {
                    path,
                    modified: values.and_then(|v| v.modified),
                    size: values.map_or(0, |v| v.size),
                }
            })
            .collect();
        let mut state = self.0.lock().unwrap();
        // An event during the read will schedule another refresh. Do not put
        // potentially stale values back after its invalidation already ran.
        if !disabled && state.generation == generation {
            state.entries = cached;
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(size: u64) -> Option<Values> {
        Some(Values {
            modified: None,
            size,
            cacheable: true,
        })
    }

    #[test]
    fn a_changed_file_costs_one_read_at_any_folder_size() {
        for count in [1, 100, 10_000] {
            let cache = MetadataCache::default();
            let files: Vec<_> = (0..count)
                .map(|i| PathBuf::from(format!("{i}.png")))
                .collect();
            let mut reads = 0;
            cache.read_with(files.clone(), |_| {
                reads += 1;
                value(1)
            });
            assert_eq!(reads, count);
            cache.invalidate(Some(std::iter::once(OsStr::new("0.png"))));
            reads = 0;
            let result = cache.read_with(files.clone(), |_| {
                reads += 1;
                value(2)
            });
            assert_eq!(reads, 1);
            assert_eq!(result[0].size, 2);
            cache.read_with(files, |_| panic!("unchanged metadata was reread"));
        }
    }

    #[test]
    fn coalesced_events_invalidate_every_affected_file() {
        let cache = MetadataCache::default();
        let files: Vec<_> = (0..10_000)
            .map(|i| PathBuf::from(format!("{i}.png")))
            .collect();
        cache.read_with(files.clone(), |_| value(1));
        for file in &files[..100] {
            cache.invalidate(Some(std::iter::once(file.file_name().unwrap())));
        }
        let mut reads = 0;
        cache.read_with(files, |_| {
            reads += 1;
            value(2)
        });
        assert_eq!(reads, 100);
    }

    #[test]
    fn an_event_during_a_read_cannot_repopulate_stale_cache() {
        let cache = MetadataCache::default();
        let files = vec![PathBuf::from("a.png")];
        cache.read_with(files.clone(), |_| {
            cache.invalidate(Some(std::iter::once(OsStr::new("a.png"))));
            value(1)
        });
        assert_eq!(cache.read_with(files, |_| value(2))[0].size, 2);
    }

    #[test]
    fn ambiguous_changes_and_failed_reads_are_retried() {
        let cache = MetadataCache::default();
        let files = vec![PathBuf::from("a.png")];
        cache.read_with(files.clone(), |_| value(1));
        cache.invalidate(None::<std::iter::Empty<&OsStr>>);
        assert_eq!(cache.read_with(files.clone(), |_| None)[0].size, 0);
        assert_eq!(cache.read_with(files, |_| value(2))[0].size, 2);
    }

    #[test]
    fn watcher_failure_disables_reuse_even_after_subsequent_reads() {
        let cache = MetadataCache::default();
        let files = vec![PathBuf::from("a.png")];
        cache.read_with(files.clone(), |_| value(1));
        cache.disable();
        assert_eq!(cache.read_with(files.clone(), |_| value(2))[0].size, 2);
        assert_eq!(cache.read_with(files, |_| value(3))[0].size, 3);
    }

    #[test]
    fn indirect_entries_are_never_cached_and_manual_refresh_rereads_all() {
        let cache = MetadataCache::default();
        let files = vec![PathBuf::from("link.png")];
        cache.read_with(files.clone(), |_| {
            Some(Values {
                modified: None,
                size: 1,
                cacheable: false,
            })
        });
        assert_eq!(cache.read_with(files, |_| value(2))[0].size, 2);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        std::fs::write(&file, [0]).unwrap();
        assert_eq!(cache.read(vec![file.clone()], true)[0].size, 1);
        std::fs::write(&file, [0; 2]).unwrap();
        assert_eq!(cache.read(vec![file], true)[0].size, 2);
    }
}
