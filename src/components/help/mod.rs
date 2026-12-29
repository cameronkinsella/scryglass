mod view;

use iced::Element;

use crate::app::Message;

pub(crate) fn view<'a>(favorites: bool) -> Element<'a, Message> {
    view::help_overlay(favorites)
}
