//! The file a menu or a file operation acts on. It is fixed when the user asks,
//! so moving to another image or folder can't redirect it.

use std::path::{Path, PathBuf};

use crate::media::pipeline::{Source, thumb_key};

use super::{Modal, Window};

/// Where the user pointed at the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The image being viewed.
    Viewer,
    /// A thumbnail, which can be any file in the list.
    Thumbnail,
}

#[derive(Debug, Clone)]
pub struct Target {
    pub source: Source,
    pub path: PathBuf,
    pub origin: Origin,
}

impl Target {
    pub fn thumbnail(source: Source, path: PathBuf) -> Self {
        Self {
            source,
            path,
            origin: Origin::Thumbnail,
        }
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Identifies the file across folders and archives.
    pub fn key(&self) -> PathBuf {
        thumb_key(&self.source, &self.path)
    }

    /// The file itself, or the archive containing it.
    pub fn disk_path(&self) -> PathBuf {
        match &self.source {
            Source::Fs => self.path.clone(),
            Source::Archive(index) => index.archive_path.clone(),
        }
    }

    /// The path as text, going on into the archive for an entry.
    pub fn full_path(&self) -> String {
        match &self.source {
            Source::Fs => self.path.to_string_lossy().into_owned(),
            Source::Archive(index) => {
                format!("{}/{}", index.archive_path.display(), self.path.display())
            }
        }
    }

    pub fn is_fs(&self) -> bool {
        matches!(self.source, Source::Fs)
    }
}

impl Window {
    /// The image being viewed.
    pub(crate) fn current_target(&self) -> Option<Target> {
        let viewer = self.viewer()?;
        Some(Target {
            source: viewer.source.clone(),
            path: viewer.nav.current().to_path_buf(),
            origin: Origin::Viewer,
        })
    }

    /// What a shortcut acts on: the open menu's file, otherwise the image being
    /// viewed.
    pub(crate) fn shortcut_target(&self) -> Option<Target> {
        match self.menu_file() {
            Some(file) => Some(file.target.clone()),
            None => self.current_target(),
        }
    }

    /// The thumbnail an open menu or dialog is about, if it was opened on one
    /// and the window still lists its folder or archive.
    pub(crate) fn marked_thumbnail(&self) -> Option<&Path> {
        let target = match &self.modal {
            Some(Modal::ConfirmDelete(target) | Modal::Rename { target, .. }) => target,
            _ => &self.menu_file()?.target,
        };
        let listed = match (&target.source, &self.viewer()?.source) {
            (Source::Fs, Source::Fs) => true,
            (Source::Archive(a), Source::Archive(b)) => a.archive_path == b.archive_path,
            _ => false,
        };
        (listed && target.origin == Origin::Thumbnail).then_some(target.path.as_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{archive_source, open_menu_on, viewing_app};

    #[test]
    fn a_file_is_its_own_disk_path_and_an_entry_is_its_archive() {
        let file = Target::thumbnail(Source::Fs, "photos/a.png".into());
        assert_eq!(file.name(), "a.png");
        assert_eq!(file.disk_path(), Path::new("photos/a.png"));
        assert_eq!(file.full_path(), "photos/a.png");
        assert!(file.is_fs());

        let dir = tempfile::tempdir().unwrap();
        let source = archive_source(&dir, &["one/a.png"]);
        let archive = dir.path().join("photos.zip");
        let entry = Target::thumbnail(source, "one/a.png".into());
        assert_eq!(entry.name(), "a.png");
        assert_eq!(entry.disk_path(), archive);
        assert_eq!(
            entry.full_path(),
            format!("{}/one/a.png", archive.display())
        );
        assert!(!entry.is_fs());
        assert_ne!(entry.key(), Path::new("one/a.png"));
    }

    #[test]
    fn shortcuts_follow_the_open_menu() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        assert_eq!(
            app.window.shortcut_target().unwrap().path,
            Path::new("a.png")
        );
        open_menu_on(&mut app, "b.png");
        assert_eq!(
            app.window.shortcut_target().unwrap().path,
            Path::new("b.png")
        );
        app.window.context_menu_pos = None;
        assert_eq!(
            app.window.shortcut_target().unwrap().path,
            Path::new("a.png")
        );
    }

    #[test]
    fn only_a_listed_thumbnail_is_marked() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        assert_eq!(app.window.marked_thumbnail(), None);

        open_menu_on(&mut app, "b.png");
        assert_eq!(app.window.marked_thumbnail(), Some(Path::new("b.png")));

        // The dialog keeps the mark once the menu has closed.
        app.window.context_menu_pos = None;
        let target = Target::thumbnail(Source::Fs, "b.png".into());
        app.window.modal = Some(Modal::ConfirmDelete(target));
        assert_eq!(app.window.marked_thumbnail(), Some(Path::new("b.png")));

        // The window moved on to an archive.
        let dir = tempfile::tempdir().unwrap();
        app.viewer_mut().unwrap().source = archive_source(&dir, &["b.png"]);
        assert_eq!(app.window.marked_thumbnail(), None);
    }

    #[test]
    fn the_image_being_viewed_marks_no_thumbnail() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.modal = app.window.current_target().map(Modal::ConfirmDelete);
        assert_eq!(app.window.marked_thumbnail(), None);
    }
}
