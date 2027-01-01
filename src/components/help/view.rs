//! Keyboard shortcut help overlay, toggled with `?`.

use iced::widget::{column, row};
use iced::{Element, Length};

use crate::app::{Message, Shared, ViewerMessage};
use crate::components::{favorites, folder_panel};
use crate::i18n::fl;
use crate::ui::{fit_labels, text, theme};

/// Every shortcut as its keys and what they do. Those of a feature that is off
/// are left out.
fn shortcuts(shared: &Shared) -> Vec<(String, String)> {
    let ctrl = |key: &str| format!("{}+{key}", fl!("key-ctrl"));
    // Named exactly, since a Ctrl-click is a right-click on macOS.
    let command = |key: &str| match cfg!(target_os = "macos") {
        true => format!("Cmd+{key}"),
        false => ctrl(key),
    };
    let shift = |key: &str| format!("{}+{key}", fl!("key-shift"));
    let mut shortcuts = vec![
        (fl!("key-arrows"), fl!("help-navigate")),
        (fl!("key-home-end"), fl!("help-first-last")),
        (fl!("key-scroll"), fl!("help-zoom")),
        (ctrl("0"), fl!("help-reset-zoom")),
        (ctrl("1"), fl!("help-zoom-100")),
        (fl!("key-double-click"), fl!("help-reset-zoom")),
        (fl!("key-drag"), fl!("help-pan")),
        (fl!("key-fullscreen"), fl!("help-fullscreen")),
        #[cfg(feature = "gallery")]
        ("G".into(), fl!("help-gallery")),
        #[cfg(feature = "gallery")]
        (
            format!("← ↑ → ↓ / {}", fl!("key-enter")),
            fl!("help-gallery-keys"),
        ),
        ("I".into(), fl!("help-info")),
        ("T".into(), fl!("help-toolbar")),
        (ctrl("C"), fl!("help-copy-image")),
        (ctrl(&shift("C")), fl!("help-copy-path")),
        (ctrl("O"), fl!("help-open")),
        (ctrl("N"), fl!("help-open-new-window")),
    ];
    if folder_panel::is_enabled(shared) {
        shortcuts.push(("B".into(), fl!("help-folder-panel")));
    }
    shortcuts.extend([
        (format!("R / {}", shift("R")), fl!("help-rotate")),
        (fl!("key-delete"), fl!("help-delete")),
        ("F2".into(), fl!("help-rename")),
        (fl!("key-right-click"), fl!("help-context-menu")),
        (
            format!(
                "{} / {}",
                command(&fl!("key-click")),
                fl!("key-middle-click")
            ),
            fl!("help-new-window"),
        ),
        ("?".into(), fl!("help-help")),
        (fl!("key-esc"), fl!("help-escape")),
    ]);
    if favorites::is_enabled(shared) {
        shortcuts.extend([
            ("S".into(), fl!("help-favorite")),
            (shift("S"), fl!("help-favorites")),
            (fl!("key-enter"), fl!("help-favorite-folder")),
        ]);
    }
    shortcuts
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
pub fn help_overlay<'a>(shared: &Shared) -> Element<'a, Message> {
    let mut rows = column![text(fl!("help-title")).size(16)]
        .spacing(8)
        .padding(18)
        .width(Length::Fixed(480.0));
    rows = rows.push(text(fl!("help-general")).size(14).style(theme::accent_text));

    let general = shortcuts(shared);
    #[cfg(feature = "video")]
    let video = video_shortcuts();
    let keys = general.iter().map(|(keys, _)| keys);
    #[cfg(feature = "video")]
    let keys = keys.chain(video.iter().map(|(keys, _)| keys));
    let keys_width = fit_labels(130.0, 0.0, 13.0, keys);

    for (keys, action) in general {
        rows = rows.push(shortcut_row(keys, action, keys_width));
    }

    #[cfg(feature = "video")]
    {
        rows = rows.push(iced::widget::rule::horizontal(1));
        rows = rows.push(text(fl!("help-video")).size(14).style(theme::accent_text));
        for (keys, action) in video {
            rows = rows.push(shortcut_row(keys, action, keys_width));
        }
    }

    crate::ui::overlay_card(rows, Message::Viewer(ViewerMessage::ToggleHelp))
}

/// One key/action line in the help card.
fn shortcut_row<'a>(keys: String, action: String, keys_width: f32) -> Element<'a, Message> {
    row![
        text(keys).size(13).width(Length::Fixed(keys_width)),
        text(action).size(13).style(theme::secondary_text),
    ]
    .spacing(12)
    .into()
}

#[cfg(test)]
mod tests {
    use super::help_overlay;
    use crate::app::test_support::empty_app;
    use iced_test::simulator;

    #[test]
    fn renders_the_shortcut_list() {
        let app = empty_app();
        let mut ui = simulator(help_overlay(&app.shared));
        assert!(ui.find("Keyboard shortcuts").is_ok());
        assert!(ui.find("General").is_ok());
        assert!(ui.find("First / last image").is_ok());
        assert!(ui.find("Open in new window").is_ok());
    }

    #[cfg(feature = "favorites")]
    #[test]
    fn favorites_shortcuts_are_listed_only_when_they_work() {
        let mut app = empty_app();
        for favorites in [false, true] {
            app.shared.config.advanced.favorites.enabled = favorites;
            let mut ui = simulator(help_overlay(&app.shared));
            for shortcut in ["S", "Shift+S", "Enter"] {
                assert_eq!(ui.find(shortcut).is_ok(), favorites, "{shortcut}");
            }
        }
    }

    #[cfg(feature = "folder-panel")]
    #[test]
    fn lists_the_folder_panel_only_when_it_is_enabled() {
        let mut app = empty_app();
        for enabled in [false, true] {
            app.shared.config.advanced.folder_panel.enabled = enabled;
            let mut ui = simulator(help_overlay(&app.shared));
            let listed = ui.find("Browse folders").is_ok();
            assert_eq!(listed, enabled);
        }
    }

    #[cfg(feature = "video")]
    #[test]
    fn shows_the_video_section() {
        let app = empty_app();
        let mut ui = simulator(help_overlay(&app.shared));
        assert!(ui.find("Video").is_ok());
        assert!(ui.find("Play / pause").is_ok());
    }
}
