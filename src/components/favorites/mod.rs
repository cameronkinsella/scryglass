//! The favorites list, shared by every window.

mod list;
mod view;

use std::path::PathBuf;

use iced::keyboard::Modifiers;
use iced::{Task, window};

use crate::app::target::Target;
use crate::app::update::push_toast;
use crate::app::{App, Envelope, Message as AppMessage, ModalMessage, Shared, Window};
use crate::components::toasts::ToastKind;
use crate::i18n::fl;
use list::full;

pub use list::Favorites;
pub(crate) use view::footer_star;

#[derive(Debug, Clone)]
pub enum Message {
    /// Add a file to the list, or remove it.
    ToggleFile(Target),
    /// The same as a shortcut, acting on [`Window::shortcut_target`].
    Toggle,
    /// The list couldn't be saved, for this reason.
    SaveFailed(String),
}

impl Message {
    /// Whether this reports finished work instead of something the user did.
    pub fn is_passive(&self) -> bool {
        !matches!(self, Self::ToggleFile(_) | Self::Toggle)
    }

    /// Whether this acts on the file of an open context menu.
    pub fn uses_menu_file(&self) -> bool {
        matches!(self, Self::Toggle)
    }
}

/// What a window did to a file that can be in the list.
#[derive(Debug)]
pub(crate) enum Change {
    /// A file was renamed, or deleted if it has no new name.
    Moved { old: PathBuf, new: Option<PathBuf> },
}

pub(crate) fn is_enabled(shared: &Shared) -> bool {
    shared.config.advanced.favorites.enabled
}

/// What `S` does with these modifiers held.
pub(crate) fn shortcut(modifiers: Modifiers) -> Option<AppMessage> {
    let held = modifiers.command() || modifiers.shift();
    (!held).then_some(AppMessage::Favorites(Message::Toggle))
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::ToggleFile(target) => toggle_file(win, shared, target),
        Message::Toggle => match win.shortcut_target() {
            Some(target) => toggle_file(win, shared, target),
            None => Task::none(),
        },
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
    if shared.config.standard.chrome.footer && !win.fullscreen && viewed == Some(target.path) {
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
        AppMessage::Modal(ModalMessage::DeleteFinished(old, Ok(()), _)) => moved(old, None),
        AppMessage::Modal(ModalMessage::RenameFinished(old, new, Ok(()), _)) => {
            moved(old, Some(new))
        }
        _ => return None,
    };
    Some((*id, change))
}

/// Carries a change into the list. The window it comes `from` may be closed by
/// now.
pub(crate) fn share(app: &mut App, from: window::Id, change: Change) -> Task<Envelope> {
    let Change::Moved { old, new } = change;
    if !is_enabled(&app.shared) || !app.shared.favorites.replace(&old, new) {
        return Task::none();
    }
    Envelope::wrap(from, save(&app.shared.favorites))
}

/// Reads the list when favorites are turned on.
pub(crate) fn on_config_change(app: &mut App, was_enabled: bool) -> Task<Envelope> {
    if !was_enabled && is_enabled(&app.shared) {
        app.shared.favorites = Favorites::new(&app.shared.config);
    }
    Task::none()
}

#[cfg(test)]
mod tests;
