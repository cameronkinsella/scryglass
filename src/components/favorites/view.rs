use iced::widget::tooltip::Position;
use iced::widget::{button, center, stack};
use iced::{Element, Length, padding};

use super::{Message, is_enabled, is_open};
use crate::app::{Message as AppMessage, Shared, Window};
use crate::i18n::fl;
use crate::ui::{icons, theme, with_tip};

/// The footer's star, filled for a favorite. `None` when favorites are off.
pub(crate) fn footer_star<'a>(win: &Window, shared: &Shared) -> Option<Element<'a, AppMessage>> {
    let target = win.current_target().filter(|_| is_enabled(shared))?;
    let is_fs = target.is_fs();
    let starred = is_fs && shared.favorites.contains(&target.path);
    let icon = if starred {
        icons::star_fill().style(theme::gold)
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
    Some(with_tip(star, hint, Position::Top))
}

/// The toolbar button that opens the list. `None` when it is turned off.
pub(crate) fn toolbar_button<'a>(win: &Window, shared: &Shared) -> Option<Element<'a, AppMessage>> {
    if !is_enabled(shared) || !shared.config.standard.chrome.favorites_button {
        return None;
    }
    let toggle = AppMessage::Favorites(Message::ToggleList);
    // The star in the font's own bookmark is too small to recognize. This one is
    // in the toolbar's color, so it looks cut out.
    let star = icons::star_fill()
        .size(8)
        .color(theme::tokens(&shared.theme()).bg_surface);
    let icon = stack![
        center(icons::bookmark_fill().size(16)),
        center(star).padding(padding::bottom(3)),
    ];
    let button = button(icon)
        .on_press_maybe((!win.gallery_open()).then_some(toggle))
        .padding(0)
        .width(30)
        .height(Length::Fill)
        .style(if is_open(win) {
            theme::menu_tab_active
        } else {
            theme::menu_tab
        });
    Some(with_tip(button, fl!("favorites-tip"), Position::Bottom))
}
