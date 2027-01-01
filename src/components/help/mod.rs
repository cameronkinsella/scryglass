mod view;

use iced::Element;

use crate::app::{Message, Shared};

pub(crate) fn view<'a>(shared: &Shared) -> Element<'a, Message> {
    view::help_overlay(shared)
}
