//! The favorites list, shared by every window.

mod browse;
mod list;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use iced::keyboard::Modifiers;
use iced::time::Instant;
use iced::{Task, window};

use crate::app::target::Target;
use crate::app::update::push_toast;
use crate::app::{App, Envelope, Message as AppMessage, ModalMessage, Shared, Window};
use crate::components::toasts::ToastKind;
use crate::config::DisplayConfig;
use crate::i18n::fl;
use list::{Files, full};

pub use browse::Browsing;
pub(crate) use browse::{files_to_sort, is_open, keep_image, open_folder};
pub use list::Favorites;
pub(crate) use view::{footer_star, toolbar_button};

#[derive(Debug, Clone)]
pub enum Message {
    /// Add a file to the list, or remove it.
    ToggleFile(Target),
    /// The same as a shortcut, acting on [`Window::shortcut_target`].
    Toggle,
    /// Browse the list, or go back to what was open before it.
    ToggleList,
    /// The first favorites that exist, in the order `display` asked for. Empty
    /// if there are none at all.
    Found {
        opened: Instant,
        files: Vec<PathBuf>,
        looked_for: Arc<Files>,
        display: DisplayConfig,
    },
    /// More of them, after the list opened.
    Arrived {
        opened: Instant,
        files: Vec<PathBuf>,
    },
    /// The list couldn't be saved, for this reason.
    SaveFailed(String),
}

impl Message {
    /// Whether this reports finished work instead of something the user did.
    pub fn is_passive(&self) -> bool {
        !matches!(self, Self::ToggleFile(_) | Self::Toggle | Self::ToggleList)
    }

    /// Whether this acts on the file of an open context menu.
    pub fn uses_menu_file(&self) -> bool {
        matches!(self, Self::Toggle)
    }
}

/// What one window did that the others need to know about.
#[derive(Debug)]
pub(crate) enum Change {
    Toggled,
    /// A file was renamed, or deleted if it has no new name.
    Moved {
        old: PathBuf,
        new: Option<PathBuf>,
    },
}

pub(crate) fn is_enabled(shared: &Shared) -> bool {
    shared.config.advanced.favorites.enabled
}

/// What `S` does with these modifiers held.
pub(crate) fn shortcut(modifiers: Modifiers) -> Option<AppMessage> {
    if modifiers.command() {
        return None;
    }
    Some(AppMessage::Favorites(if modifiers.shift() {
        Message::ToggleList
    } else {
        Message::Toggle
    }))
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::ToggleFile(target) => toggle_file(win, shared, target),
        Message::Toggle => match win.shortcut_target() {
            Some(target) => toggle_file(win, shared, target),
            None => Task::none(),
        },
        Message::ToggleList => browse::toggle(win, shared),
        Message::Found {
            opened,
            files,
            looked_for,
            display,
        } => browse::open(win, shared, opened, files, looked_for, &display),
        Message::Arrived { opened, files } => browse::arrive(win, shared, opened, files),
        Message::SaveFailed(reason) => {
            let text = fl!("favorites-unsaved", reason = reason);
            push_toast(win, shared, ToastKind::Error, text)
        }
    }
}

/// Adds a file to the list or removes it. A toast says so where the footer's
/// star doesn't show it.
fn toggle_file(win: &mut Window, shared: &mut Shared, target: Target) -> Task<AppMessage> {
    win.context_menu_pos = None;
    if !target.is_fs() {
        return push_toast(win, shared, ToastKind::Info, fl!("favorite-archive"));
    }
    let path = full(&target.path);
    // The list is saved as text, which can't hold every name.
    if path.to_str().is_none() {
        let reason = std::io::ErrorKind::InvalidFilename.to_string();
        return update(win, shared, Message::SaveFailed(reason));
    }
    let favorites = match shared.favorites.readable() {
        Ok(favorites) => favorites,
        Err(reason) => return report_unreadable(win, shared, reason),
    };
    let done = if favorites.toggle(path) {
        fl!("favorite-added")
    } else {
        fl!("favorite-removed")
    };
    let saved = save(favorites);
    let viewed = win.current_target().map(|target| target.path);
    let has_star = shared.config.standard.chrome.footer && !win.fullscreen && !win.gallery_open();
    if has_star && viewed == Some(target.path) {
        return saved;
    }
    Task::batch([saved, push_toast(win, shared, ToastKind::Info, done)])
}

fn report_unreadable(win: &mut Window, shared: &mut Shared, reason: String) -> Task<AppMessage> {
    let text = fl!("favorites-unreadable", reason = reason);
    push_toast(win, shared, ToastKind::Error, text)
}

fn save(favorites: &Favorites) -> Task<AppMessage> {
    Task::future(favorites.save()).then(|saved| match saved {
        Ok(()) => Task::none(),
        Err(reason) => Task::done(Message::SaveFailed(reason).into()),
    })
}

/// The change `envelope` makes to the list, and the window it comes from.
pub(crate) fn change_in(envelope: &Envelope) -> Option<(window::Id, Change)> {
    let Envelope::Win(id, message) = envelope else {
        return None;
    };
    let moved = |old: &PathBuf, new: Option<&PathBuf>| Change::Moved {
        old: full(old),
        new: new.map(|new| full(new)),
    };
    let change = match message {
        AppMessage::Favorites(Message::Toggle | Message::ToggleFile(_)) => Change::Toggled,
        AppMessage::Modal(ModalMessage::DeleteFinished(old, Ok(()), _)) => moved(old, None),
        AppMessage::Modal(ModalMessage::RenameFinished(old, new, Ok(()), _)) => {
            moved(old, Some(new))
        }
        _ => return None,
    };
    Some((*id, change))
}

/// Carries a change into every window that is browsing the list, after the
/// window `from` handled it. That one may be closed by now.
pub(crate) fn share(app: &mut App, from: window::Id, change: Change) -> Task<Envelope> {
    let App { shared, windows } = app;
    if !is_enabled(shared) {
        return Task::none();
    }
    let mut tasks = Vec::new();
    if let Change::Moved { old, new } = &change
        && shared.favorites.replace(old, new.clone())
    {
        tasks.push(Envelope::wrap(from, save(&shared.favorites)));
    }
    for (&id, win) in windows.iter_mut() {
        keep_image(win);
        if let Change::Moved { old, new } = &change {
            let followed = browse::follow(win, shared, old, new.as_deref());
            tasks.push(Envelope::wrap(id, followed));
        }
        tasks.push(Envelope::wrap(id, browse::look_for_new(win, shared)));
        let gallery = crate::components::gallery::settle(win, shared);
        tasks.push(Envelope::wrap(id, gallery));
    }
    Task::batch(tasks)
}

/// Reads the list when favorites are turned on, and closes it in every window
/// when they are turned off.
pub(crate) fn on_config_change(app: &mut App, was_enabled: bool) -> Task<Envelope> {
    let App { shared, windows } = app;
    match (was_enabled, is_enabled(shared)) {
        (false, true) => {
            shared.favorites = Favorites::new(&shared.config);
            Task::none()
        }
        (true, false) => Task::batch(windows.iter_mut().map(|(&id, win)| {
            browse::cancel(win);
            Envelope::wrap(id, browse::leave(win, shared))
        })),
        _ => Task::none(),
    }
}

#[cfg(test)]
mod tests;
