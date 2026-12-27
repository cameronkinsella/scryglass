//! Stands in for the folder panel in builds without it.

use iced::{Element, Task};

use crate::app::{Message as AppMessage, Shared, Window};
use crate::media::pipeline::Source;

/// There are none.
#[derive(Debug, Clone)]
pub enum Message {}

impl Message {
    pub fn is_passive(&self) -> bool {
        match *self {}
    }
}

#[derive(Debug, Default)]
pub struct FolderPanel;

impl FolderPanel {
    pub(crate) fn is_open(&self) -> bool {
        false
    }

    pub(crate) fn holds_back(&self, _: &AppMessage) -> bool {
        false
    }

    pub(crate) fn make_way_for(&mut self, _: &AppMessage) {}
}

pub(crate) fn is_enabled(_: &Shared) -> bool {
    false
}

pub(crate) fn shortcut() -> Option<AppMessage> {
    None
}

pub(crate) fn on_config_change(_: &mut Window, _: &Shared) {}

pub(crate) fn on_open(_: &mut Window, _: &Shared, _: &Source) {}

pub(crate) fn update(_: &mut Window, _: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {}
}

pub(crate) fn view<'a>(_: &'a Window, _: &'a Shared) -> Element<'a, AppMessage> {
    crate::components::empty()
}

pub(crate) fn beside_menus<'a>(
    menus: Element<'a, AppMessage>,
    _: &Window,
    _: &Shared,
) -> Element<'a, AppMessage> {
    menus
}
