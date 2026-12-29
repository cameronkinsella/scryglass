//! Stands in for the favorites in builds without them.

use std::path::PathBuf;

use iced::keyboard::Modifiers;
use iced::{Element, Task, window};

use crate::app::state::Viewer;
use crate::app::target::Target;
use crate::app::{App, Envelope, Message as AppMessage, Shared, Window};
use crate::config::AppConfig;

/// There are none.
#[derive(Debug, Clone)]
pub enum Message {}

impl Message {
    pub fn is_passive(&self) -> bool {
        match *self {}
    }

    pub fn uses_menu_file(&self) -> bool {
        match *self {}
    }
}

/// No viewer browses favorites.
#[derive(Debug)]
pub enum Browsing {}

#[derive(Debug, Default)]
pub struct Favorites;

impl Favorites {
    pub(crate) fn new(_: &AppConfig) -> Self {
        Self
    }

    pub(crate) fn save(&self) -> impl Future<Output = ()> + Send + use<> {
        std::future::ready(())
    }
}

/// No window changes a list.
#[derive(Debug)]
pub(crate) enum Change {}

pub(crate) fn is_enabled(_: &Shared) -> bool {
    false
}

pub(crate) fn shortcut(_: Modifiers) -> Option<AppMessage> {
    None
}

pub(crate) fn update(_: &mut Window, _: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {}
}

pub(crate) fn change_in(_: &Envelope) -> Option<(window::Id, Change)> {
    None
}

pub(crate) fn share(_: &mut App, _: window::Id, change: Change) -> Task<Envelope> {
    match change {}
}

pub(crate) fn files_to_sort(viewer: &Viewer) -> Vec<PathBuf> {
    viewer.nav.files().to_vec()
}

pub(crate) fn on_config_change(_: &mut App, _was_enabled: bool) -> Task<Envelope> {
    Task::none()
}

pub(crate) fn is_open(_: &Window) -> bool {
    false
}

pub(crate) fn keep_image(_: &mut Window) {}

pub(crate) fn open_folder(_: &mut Window, _: &mut Shared, _: Target) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn footer_star<'a>(_: &Window, _: &Shared) -> Option<Element<'a, AppMessage>> {
    None
}

pub(crate) fn toolbar_button<'a>(_: &Window, _: &Shared) -> Option<Element<'a, AppMessage>> {
    None
}
