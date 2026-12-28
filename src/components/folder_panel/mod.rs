//! The folder panel: a list of subfolders and archives over the image, to
//! open another one without leaving the window.

mod keys;
mod panel;
mod places;
mod reader;
mod view;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;

use crate::app::state::Viewer;
use crate::app::update::open;
use crate::app::{Message as AppMessage, OpenMessage, Shared, Window};
use crate::app::{ToolbarMessage, ViewerMessage};
use crate::i18n::fl;
use crate::media::pipeline::Source;
use crate::paths::{absolute, same_path};

use panel::Panel;
pub use reader::Entry;
pub(crate) use view::{beside_menus, view};

#[derive(Debug, Clone)]
pub enum Message {
    /// The shortcut, which only opens: once open, the panel has the keyboard.
    Show,
    Toggle,
    /// A read of this folder finished.
    Listed(PathBuf, Result<Arc<[Entry]>, String>),
    Filter(String),
    Key(Key),
    OpenRow(usize),
    LookInside(usize),
    /// A folder in the path was clicked, or the drives at its start.
    GoUpTo(PathBuf),
    Scrolled(f32),
}

/// What the keyboard does in the open panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    LookInside,
    GoUp,
    Open,
    Close,
}

impl Message {
    /// Arrives by itself, not because the user did something.
    pub fn is_passive(&self) -> bool {
        matches!(self, Self::Listed(..) | Self::Scrolled(_))
    }
}

/// One window's folder panel.
#[derive(Debug, Default)]
pub struct FolderPanel {
    open: Option<Box<Panel>>,
    /// The image that was on screen before the open archive.
    came_from: Option<PathBuf>,
}

impl FolderPanel {
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether `message` is a shortcut to hold back from the image while the
    /// panel has the keyboard. Fullscreen can still be toggled under it.
    pub(crate) fn holds_back(&self, message: &AppMessage) -> bool {
        self.is_open() && !matches!(message, AppMessage::Viewer(ViewerMessage::ToggleFullscreen))
    }

    /// Close for a menu, which takes the panel's place.
    pub(crate) fn make_way_for(&mut self, message: &AppMessage) {
        if matches!(message, AppMessage::Toolbar(m) if !matches!(m, ToolbarMessage::ToggleToolbar))
        {
            self.open = None;
        }
    }
}

pub(crate) fn is_enabled(shared: &Shared) -> bool {
    shared.config.advanced.folder_panel.enabled
}

/// What `B` does.
pub(crate) fn shortcut() -> Option<AppMessage> {
    Some(AppMessage::FolderPanel(Message::Show))
}

pub(crate) fn on_config_change(win: &mut Window, shared: &Shared) {
    if !is_enabled(shared) {
        win.folder_panel = FolderPanel::default();
    }
}

/// A file, folder, or archive has opened and `source` is about to replace the
/// one on screen.
pub(crate) fn on_open(win: &mut Window, shared: &Shared, source: &Source) {
    if !is_enabled(shared) {
        return;
    }
    win.folder_panel.open = None;
    let leaving = win.viewer().filter(|viewer| viewer.is_fs());
    let image = leaving.and_then(|viewer| absolute(viewer.nav.current()));
    match source {
        Source::Fs => win.folder_panel.came_from = None,
        Source::Archive(_) if image.is_some() => win.folder_panel.came_from = image,
        // From one archive to another, the image stays the same.
        Source::Archive(_) => {}
    }
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    let height = view::list_height(win, shared);
    let Some(panel) = win.folder_panel.open.as_deref_mut() else {
        return match message {
            Message::Show | Message::Toggle => show(win, shared),
            _ => Task::none(),
        };
    };
    let lists_drives = places::is_drives(&panel.dir);
    let task = match message {
        Message::Show => return Task::none(),
        Message::Toggle | Message::Key(Key::Close) => {
            win.folder_panel.open = None;
            return Task::none();
        }
        // A drive or a server isn't opened itself.
        Message::Key(Key::Open) if lists_drives => panel.look_into(panel.selected),
        Message::OpenRow(row) if lists_drives => panel.look_into(row),
        Message::Key(Key::Open) => {
            let row = panel.selected;
            return open_row(win, shared, row);
        }
        Message::OpenRow(row) => return open_row(win, shared, row),
        Message::Scrolled(offset) => {
            panel.scroll = offset;
            return Task::none();
        }
        Message::Listed(dir, result) => {
            panel.listed(&dir, result);
            Task::none()
        }
        Message::Filter(filter) => {
            panel.set_filter(filter);
            Task::none()
        }
        Message::Key(Key::Up) => {
            panel.select_previous();
            Task::none()
        }
        Message::Key(Key::Down) => {
            panel.select_next();
            Task::none()
        }
        Message::Key(Key::LookInside) => panel.look_into(panel.selected),
        Message::LookInside(row) => panel.look_into(row),
        Message::Key(Key::GoUp) => panel.go_up(),
        Message::GoUpTo(dir) => panel.go_up_to(dir),
    };
    panel.scroll = panel.scroll_to_selected(height);
    let offset = AbsoluteOffset {
        x: 0.0,
        y: panel.scroll,
    };
    Task::batch([
        task.map(AppMessage::FolderPanel),
        operation::scroll_to(view::list_id(win.id), offset),
    ])
}

fn show(win: &mut Window, shared: &Shared) -> Task<AppMessage> {
    if win.modal.is_some() {
        return Task::none();
    }
    let Some(shown) = win.viewer().and_then(shown_container) else {
        return Task::none();
    };
    let (dir, target) = match shown {
        Container::Folder(dir) => (dir, None),
        Container::Archive(path) => {
            let Some(dir) = path.parent() else {
                return Task::none();
            };
            (dir.to_path_buf(), path.file_name().map(OsStr::to_owned))
        }
    };
    win.help_open = false;
    win.zoom_slider_open = false;
    let show_hidden = shared.config.advanced.folder_panel.show_hidden;
    let (panel, read) = Panel::open(dir, target, show_hidden);
    win.folder_panel.open = Some(Box::new(panel));
    read.map(AppMessage::FolderPanel)
}

/// Open the folder or archive at `row`. The panel stays until it has opened,
/// so one without images leaves the list as it was.
fn open_row(win: &mut Window, shared: &mut Shared, row: usize) -> Task<AppMessage> {
    let panel = win.folder_panel.open.as_deref();
    let Some(chosen) = panel.and_then(|panel| panel.path(row)) else {
        return Task::none();
    };
    let shown = win.viewer().and_then(shown_container);
    if shown.is_some_and(|shown| same_path(shown.path(), &chosen)) {
        win.folder_panel.open = None;
        return Task::none();
    }
    let came_from = win.folder_panel.came_from.clone();
    let Some(image) = came_from.filter(|image| {
        let folder = image.parent();
        folder.is_some_and(|folder| same_path(folder, &chosen))
    }) else {
        return open::update(win, shared, OpenMessage::FileDialogResult(Some(chosen)));
    };
    Task::perform(
        async move {
            match tokio::fs::try_exists(&image).await {
                Ok(true) => image,
                _ => chosen,
            }
        },
        |path| AppMessage::Open(OpenMessage::FileDialogResult(Some(path))),
    )
}

/// The folder or archive whose images are on screen.
#[derive(Debug, PartialEq)]
enum Container {
    Folder(PathBuf),
    Archive(PathBuf),
}

impl Container {
    fn path(&self) -> &Path {
        match self {
            Self::Folder(path) | Self::Archive(path) => path,
        }
    }
}

fn shown_container(viewer: &Viewer) -> Option<Container> {
    match &viewer.source {
        Source::Fs => {
            let image = absolute(viewer.nav.current())?;
            Some(Container::Folder(image.parent()?.to_path_buf()))
        }
        Source::Archive(index) => Some(Container::Archive(absolute(&index.archive_path)?)),
    }
}

/// How a place is called on screen. A root shows as `/`, or as `C:` on Windows.
fn display_name(path: &Path) -> String {
    if places::is_drives(path) {
        return fl!("folder-panel-drives");
    }
    if let Some(name) = path.file_name() {
        return name.to_string_lossy().into_owned();
    }
    let root = places::entry_name(path);
    let root = root.to_string_lossy();
    root.strip_suffix('\\').unwrap_or(&root).to_owned()
}

#[cfg(test)]
mod tests;
