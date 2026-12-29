use std::time::Duration;

use iced::Element;
use iced::widget::{button, tooltip};

use super::{Message, is_enabled};
use crate::app::{Message as AppMessage, Shared, Window};
use crate::i18n::fl;
use crate::ui::{icons, text, theme};

const TIP_DELAY: Duration = Duration::from_millis(500);

/// The footer's star, filled for a favorite. `None` when favorites are off.
pub(crate) fn footer_star<'a>(win: &Window, shared: &Shared) -> Option<Element<'a, AppMessage>> {
    let target = win.current_target().filter(|_| is_enabled(shared))?;
    let is_fs = target.is_fs();
    let starred = is_fs && shared.favorites.contains(&target.path);
    let icon = if starred {
        icons::star_fill().style(theme::star)
    } else {
        icons::star()
    };
    let hint = if !is_fs {
        fl!("favorite-archive")
    } else if starred {
        fl!("favorite-remove")
    } else {
        fl!("favorite-add")
    };
    let star = button(icon.size(13))
        .on_press_maybe(is_fs.then_some(AppMessage::Favorites(Message::ToggleFile(target))))
        .padding([2, 6])
        .style(theme::menu_item);
    Some(with_tip(star, hint, tooltip::Position::Top))
}

fn with_tip<'a>(
    content: impl Into<Element<'a, AppMessage>>,
    hint: String,
    position: tooltip::Position,
) -> Element<'a, AppMessage> {
    tooltip(content, text(hint).size(13), position)
        .delay(TIP_DELAY)
        .gap(4)
        .padding(6)
        .style(theme::panel)
        .into()
}
