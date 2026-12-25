//! Keyboard shortcut help overlay, toggled with `?`.

use iced::widget::{column, row, text};
use iced::{Element, Length};

use crate::app::{Message, ViewerMessage};
use crate::i18n::fl;
use crate::ui::theme;

/// Every shortcut as its keys and what they do.
fn shortcuts() -> Vec<(String, String)> {
    let ctrl = |key: &str| format!("{}+{key}", fl!("key-ctrl"));
    let shift = |key: &str| format!("{}+{key}", fl!("key-shift"));
    vec![
        (fl!("key-arrows"), fl!("help-navigate")),
        (fl!("key-home-end"), fl!("help-first-last")),
        (fl!("key-scroll"), fl!("help-zoom")),
        (ctrl("0"), fl!("help-reset-zoom")),
        (ctrl("1"), fl!("help-zoom-100")),
        (fl!("key-double-click"), fl!("help-reset-zoom")),
        (fl!("key-drag"), fl!("help-pan")),
        (fl!("key-fullscreen"), fl!("help-fullscreen")),
        ("I".into(), fl!("help-info")),
        ("T".into(), fl!("help-toolbar")),
        (ctrl("C"), fl!("help-copy-image")),
        (ctrl(&shift("C")), fl!("help-copy-path")),
        (ctrl("O"), fl!("help-open")),
        (format!("R / {}", shift("R")), fl!("help-rotate")),
        (fl!("key-delete"), fl!("help-delete")),
        ("F2".into(), fl!("help-rename")),
        (fl!("key-right-click"), fl!("help-context-menu")),
        ("?".into(), fl!("help-help")),
        (fl!("key-esc"), fl!("help-escape")),
    ]
}

#[cfg(feature = "video")]
fn video_shortcuts() -> Vec<(String, String)> {
    vec![
        (fl!("key-space"), fl!("help-play-pause")),
        (fl!("key-up-down"), fl!("help-volume")),
        ("M".into(), fl!("help-mute")),
        ("J / L".into(), fl!("help-seek")),
        (". / ,".into(), fl!("help-step")),
    ]
}

/// Render the centered help card.
pub fn help_overlay<'a>() -> Element<'a, Message> {
    let mut rows = column![text(fl!("help-title")).size(16)]
        .spacing(8)
        .padding(18)
        .width(Length::Fixed(480.0));
    rows = rows.push(text(fl!("help-general")).size(14).style(theme::accent_text));

    for (keys, action) in shortcuts() {
        rows = rows.push(shortcut_row(keys, action));
    }

    #[cfg(feature = "video")]
    {
        rows = rows.push(iced::widget::rule::horizontal(1));
        rows = rows.push(text(fl!("help-video")).size(14).style(theme::accent_text));
        for (keys, action) in video_shortcuts() {
            rows = rows.push(shortcut_row(keys, action));
        }
    }

    crate::ui::overlay_card(rows, Message::Viewer(ViewerMessage::ToggleHelp))
}

/// One key/action line in the help card.
fn shortcut_row<'a>(keys: String, action: String) -> Element<'a, Message> {
    row![
        text(keys).size(13).width(Length::Fixed(130.0)),
        text(action).size(13).style(theme::secondary_text),
    ]
    .spacing(12)
    .into()
}

#[cfg(test)]
mod tests {
    use super::help_overlay;
    use iced_test::simulator;

    #[test]
    fn renders_the_shortcut_list() {
        let mut ui = simulator(help_overlay());
        assert!(ui.find("Keyboard shortcuts").is_ok());
        assert!(ui.find("General").is_ok());
        assert!(ui.find("First / last image").is_ok());
    }

    #[cfg(feature = "video")]
    #[test]
    fn shows_the_video_section() {
        let mut ui = simulator(help_overlay());
        assert!(ui.find("Video").is_ok());
        assert!(ui.find("Play / pause").is_ok());
    }
}
