//! Stands in for the gallery in builds without it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use iced::{Element, Task};

use crate::app::state::Thumb;
use crate::app::{Message as AppMessage, Shared, Window};

/// Nothing sends these.
#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
}

impl Message {
    pub fn is_passive(&self) -> bool {
        false
    }

    pub fn is_shared(&self) -> bool {
        false
    }
}

pub struct Gallery {
    pub open: bool,
    pub loading: bool,
}

pub(crate) fn toolbar_button<'a>(_: &Window, _: &Shared) -> Option<Element<'a, AppMessage>> {
    None
}

pub fn is_enabled(_shared: &Shared) -> bool {
    false
}

pub(crate) fn update(_: &mut Window, _: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::Toggle => Task::none(),
    }
}

pub(crate) fn view<'a>(_: &'a Window, _: &'a Shared) -> Option<Element<'a, AppMessage>> {
    None
}

pub(crate) fn escape(_: &mut Window, _: &mut Shared) -> Option<Task<AppMessage>> {
    None
}

pub(crate) fn settle(_: &mut Window, _: &mut Shared) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn refresh(_: &mut Window, _: &mut Shared) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn on_state_change(_: &mut Window, _: &mut Shared) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn on_config_change(_: &mut Window, _: &mut Shared) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn copy_of(_: &Shared, _: &Path) -> Option<Thumb> {
    None
}

pub(crate) fn purge(_: &mut Shared, _: PathBuf) -> Task<AppMessage> {
    Task::none()
}

pub(crate) fn reconcile<'a>(_: &Path, _: impl IntoIterator<Item = &'a OsStr>) {}

#[cfg(feature = "disk-thumbs")]
pub(crate) fn clear_saved() {}

pub(crate) fn saved_bytes() -> u64 {
    0
}

/// Nothing holds copies to collect.
pub(crate) fn collect(_: &mut Shared) {}
