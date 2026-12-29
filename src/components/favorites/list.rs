//! The list itself: read once, kept in memory, and saved as a whole.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, save};
use crate::i18n::fl;
use crate::paths;

/// Files by their [`key`].
pub(super) type Files = BTreeMap<PathBuf, PathBuf>;

#[derive(Debug, Default)]
pub struct Favorites {
    path: Option<PathBuf>,
    files: Arc<Files>,
    /// Why the file couldn't be read. The list must not change then, since
    /// saving it would replace that file.
    unreadable: Option<String>,
    /// The save ticket of the last change, or 0 before the first.
    last_change: u64,
}

// Strict, because a save writes back only what was understood.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Contents {
    files: Vec<PathBuf>,
}

impl Favorites {
    /// Reads the saved list if favorites are on.
    pub(crate) fn new(config: &AppConfig) -> Self {
        if !config.advanced.favorites.enabled {
            return Self::default();
        }
        Self::load(AppConfig::path().map(|path| path.with_file_name("favorites.toml")))
    }

    pub(super) fn load(path: Option<PathBuf>) -> Self {
        let read = match &path {
            Some(path) => read(path),
            None => Err(fl!("config-no-location")),
        };
        let (files, unreadable) = match read {
            Ok(files) => (files, None),
            Err(reason) => (Files::new(), Some(reason)),
        };
        Self {
            path,
            files: Arc::new(files),
            unreadable,
            last_change: 0,
        }
    }

    /// The list, for changing or browsing it. Tries again if it couldn't be
    /// read, since the file may have been fixed.
    ///
    /// # Errors
    ///
    /// The reason if it still can't be read.
    pub(super) fn readable(&mut self) -> Result<&mut Self, String> {
        if self.unreadable.is_some() {
            *self = Self::load(self.path.take());
        }
        match &self.unreadable {
            Some(reason) => Err(reason.clone()),
            None => Ok(self),
        }
    }

    pub(super) fn files(&self) -> &Arc<Files> {
        &self.files
    }

    pub(super) fn contains(&self, file: &Path) -> bool {
        self.files.contains_key(&key(file))
    }

    /// Adds `file` or removes it. Returns whether it was added.
    pub(super) fn toggle(&mut self, file: PathBuf) -> bool {
        let files = Arc::make_mut(&mut self.files);
        let key = key(&file);
        let added = files.remove(&key).is_none();
        if added {
            files.insert(key, file);
        }
        self.last_change = save::ticket();
        added
    }

    /// Replaces `old` with its new name, or removes it if there is none.
    /// Returns whether it was listed.
    pub(super) fn replace(&mut self, old: &Path, new: Option<PathBuf>) -> bool {
        if !self.contains(old) {
            return false;
        }
        let files = Arc::make_mut(&mut self.files);
        files.remove(&key(old));
        files.extend(new.map(|new| (key(&new), new)));
        self.last_change = save::ticket();
        true
    }

    /// Writes the list as it is now, unless its last change is already saved.
    ///
    /// # Errors
    ///
    /// The reason if it can't be saved. The file keeps its old contents.
    pub(crate) fn save(&self) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let (path, files, ticket) = (self.path.clone(), self.files.clone(), self.last_change);
        async move {
            let Some(path) = path else {
                return Ok(());
            };
            let files = Arc::unwrap_or_clone(files).into_values().collect();
            let text = toml::to_string_pretty(&Contents { files }).map_err(|e| e.to_string())?;
            let saved = save::write(&path, &text, ticket).await;
            saved.map_err(|error| error.to_string())
        }
    }
}

fn read(path: &Path) -> Result<Files, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map(|contents: Contents| {
                let files = contents.files.into_iter();
                files.map(|file| (key(&file), file)).collect()
            })
            .map_err(|error| error.message().to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Files::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// `path` as the list holds it. A file opened from a command line may have a
/// relative one.
pub(super) fn full(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

/// `path` without the detours a command line can have in it. Only for comparing,
/// since leaving out a `..` that follows a link leads somewhere else.
pub(super) fn direct(path: &Path) -> PathBuf {
    paths::absolute(path).unwrap_or_else(|| path.into())
}

/// The same for every spelling of `path`.
pub(super) fn key(path: &Path) -> PathBuf {
    paths::comparable(&direct(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(dir: &Path) -> Favorites {
        Favorites::load(Some(dir.join("favorites.toml")))
    }

    #[tokio::test]
    async fn a_saved_list_reads_back_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let mut favorites = list(dir.path());
        assert!(favorites.files.is_empty(), "nothing is saved yet");
        for name in ["b.png", "it's \"ü\"\n.png", "gone.png"] {
            assert!(favorites.toggle(dir.path().join(name)));
        }
        assert!(!favorites.toggle(dir.path().join("gone.png")));
        assert!(favorites.replace(
            &dir.path().join("b.png"),
            Some(dir.path().join("renamed.png"))
        ));
        favorites.save().await.unwrap();
        assert_eq!(list(dir.path()).files, favorites.files);
        assert_eq!(favorites.files.len(), 2);
    }

    #[tokio::test]
    async fn nothing_is_written_when_nothing_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut favorites = list(dir.path());
        assert!(!favorites.replace(Path::new("unlisted.png"), None));
        favorites.save().await.unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        // Closing the window saves again, for a change that isn't written yet.
        let file = dir.path().join("favorites.toml");
        favorites.toggle("a.png".into());
        favorites.save().await.unwrap();
        std::fs::remove_file(&file).unwrap();
        favorites.save().await.unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_file_it_does_not_understand_is_read_again_once_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("favorites.toml");
        for text in ["files = [", "file = ['a.png']", "files = []\nother = 1"] {
            std::fs::write(&file, text).unwrap();
            let mut favorites = list(dir.path());
            assert!(favorites.readable().is_err(), "{text}");
            std::fs::write(&file, "files = ['a.png']").unwrap();
            assert_eq!(favorites.readable().unwrap().files.len(), 1);
        }
        assert!(Favorites::load(None).readable().is_err());
    }
}
