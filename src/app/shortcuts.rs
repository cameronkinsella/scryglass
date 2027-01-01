//! Keyboard shortcut mapping: one tested table instead of scattered
//! match arms.
//!
//! Navigation keys (arrows, A/D) are NOT mapped here: their press/repeat/
//! release lifecycle drives hold-to-scroll and stays in the event handler.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::app::{
    ContextMenuMessage, GalleryMessage, Message, ModalMessage, OpenMessage, ToolbarMessage,
    VideoMessage, ViewerMessage,
};

/// Map a (non-repeat) key press to a message.
pub fn map_press(key: &Key, modifiers: Modifiers) -> Option<Message> {
    let ctrl = modifiers.command();
    let shift = modifiers.shift();

    match key {
        Key::Named(Named::Escape) => Some(Message::Viewer(ViewerMessage::Escape)),
        Key::Named(Named::Home) => Some(Message::Viewer(ViewerMessage::First)),
        Key::Named(Named::End) => Some(Message::Viewer(ViewerMessage::Last)),
        Key::Named(Named::F11) => Some(Message::Viewer(ViewerMessage::ToggleFullscreen)),
        Key::Named(Named::Delete) => Some(Message::Modal(ModalMessage::RequestDelete)),
        Key::Named(Named::F2) => Some(Message::Modal(ModalMessage::RequestRename)),
        Key::Named(Named::Enter) => Some(Message::Modal(ModalMessage::Submit)),
        // Video transport (no-ops when nothing is playing).
        Key::Named(Named::Space) => Some(Message::VideoControls(VideoMessage::PlayPause)),
        Key::Named(Named::ArrowUp) => Some(Message::VideoControls(VideoMessage::NudgeVolume(0.1))),
        Key::Named(Named::ArrowDown) => {
            Some(Message::VideoControls(VideoMessage::NudgeVolume(-0.1)))
        }

        Key::Character(c) => match c.as_str() {
            "f" | "F" if !ctrl => Some(Message::Viewer(ViewerMessage::ToggleFullscreen)),
            "g" | "G" if !ctrl => Some(Message::Gallery(GalleryMessage::Toggle)),
            "i" | "I" if !ctrl => Some(Message::Viewer(ViewerMessage::ToggleInfo)),
            "t" | "T" if !ctrl => Some(Message::Toolbar(ToolbarMessage::ToggleToolbar)),
            "r" if !ctrl => Some(Message::Viewer(ViewerMessage::Rotate(1))),
            "R" if !ctrl => Some(Message::Viewer(ViewerMessage::Rotate(3))),
            "s" | "S" => crate::components::favorites::shortcut(modifiers),
            "b" | "B" if !ctrl => crate::components::folder_panel::shortcut(),
            "?" => Some(Message::Viewer(ViewerMessage::ToggleHelp)),
            "+" | "=" => Some(Message::Viewer(ViewerMessage::ZoomStep(1))),
            "-" => Some(Message::Viewer(ViewerMessage::ZoomStep(-1))),
            "0" if ctrl => Some(Message::Viewer(ViewerMessage::ResetZoom)),
            "1" if ctrl => Some(Message::Viewer(ViewerMessage::ZoomActual)),
            // Shift+Ctrl+C arrives as the shifted character "C".
            "c" | "C" if ctrl && shift => {
                Some(Message::ContextMenu(ContextMenuMessage::CopyFilePath))
            }
            "c" if ctrl => Some(Message::ContextMenu(ContextMenuMessage::CopyImage)),
            "n" | "N" if ctrl => Some(Message::ContextMenu(ContextMenuMessage::OpenNewWindow)),
            "o" | "O" if ctrl => Some(Message::Open(OpenMessage::OpenFile)),
            "m" | "M" if !ctrl => Some(Message::VideoControls(VideoMessage::ToggleMute)),
            "j" | "J" if !ctrl => Some(Message::VideoControls(VideoMessage::SeekBy(-10.0))),
            "l" | "L" if !ctrl => Some(Message::VideoControls(VideoMessage::SeekBy(10.0))),
            "." if !ctrl => Some(Message::VideoControls(VideoMessage::StepFrame(1))),
            "," if !ctrl => Some(Message::VideoControls(VideoMessage::StepFrame(-1))),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::Modifiers;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    /// The platform command modifier, matching `Modifiers::command()`:
    /// Cmd on macOS, Ctrl everywhere else.
    fn cmd() -> Modifiers {
        if cfg!(target_os = "macos") {
            Modifiers::LOGO
        } else {
            Modifiers::CTRL
        }
    }

    #[test]
    fn fullscreen_keys() {
        assert!(matches!(
            map_press(&Key::Named(Named::F11), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::ToggleFullscreen))
        ));
        assert!(matches!(
            map_press(&ch("f"), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::ToggleFullscreen))
        ));
    }

    #[cfg(feature = "favorites")]
    #[test]
    fn s_goes_by_the_shift_key_since_caps_lock_changes_the_letter() {
        use crate::components::favorites;
        for key in ["s", "S"] {
            assert!(matches!(
                map_press(&ch(key), Modifiers::default()),
                Some(Message::Favorites(favorites::Message::Toggle))
            ));
            assert!(matches!(
                map_press(&ch(key), Modifiers::SHIFT),
                Some(Message::Favorites(favorites::Message::ToggleList))
            ));
            assert!(map_press(&ch(key), cmd()).is_none());
        }
    }

    #[cfg(feature = "folder-panel")]
    #[test]
    fn b_opens_the_folder_panel() {
        use crate::components::folder_panel;
        for key in ["b", "B"] {
            assert!(matches!(
                map_press(&ch(key), Modifiers::default()),
                Some(Message::FolderPanel(folder_panel::Message::Show))
            ));
            assert!(map_press(&ch(key), cmd()).is_none());
        }
    }

    #[test]
    fn g_toggles_the_gallery() {
        for key in ["g", "G"] {
            assert!(matches!(
                map_press(&ch(key), Modifiers::default()),
                Some(Message::Gallery(GalleryMessage::Toggle))
            ));
        }
        assert!(map_press(&ch("g"), cmd()).is_none());
    }

    #[test]
    fn zoom_keys() {
        assert!(matches!(
            map_press(&ch("+"), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::ZoomStep(1)))
        ));
        assert!(matches!(
            map_press(&ch("-"), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::ZoomStep(-1)))
        ));
        assert!(matches!(
            map_press(&ch("0"), cmd()),
            Some(Message::Viewer(ViewerMessage::ResetZoom))
        ));
        assert!(matches!(
            map_press(&ch("1"), cmd()),
            Some(Message::Viewer(ViewerMessage::ZoomActual))
        ));
        // Bare digits do nothing.
        assert!(map_press(&ch("0"), Modifiers::default()).is_none());
    }

    #[test]
    fn home_end_navigate() {
        assert!(matches!(
            map_press(&Key::Named(Named::Home), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::First))
        ));
        assert!(matches!(
            map_press(&Key::Named(Named::End), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::Last))
        ));
    }

    #[test]
    fn rotation_distinguishes_shift() {
        assert!(matches!(
            map_press(&ch("r"), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::Rotate(1)))
        ));
        assert!(matches!(
            map_press(&ch("R"), Modifiers::SHIFT),
            Some(Message::Viewer(ViewerMessage::Rotate(3)))
        ));
    }

    #[test]
    fn help_key() {
        assert!(matches!(
            map_press(&ch("?"), Modifiers::SHIFT),
            Some(Message::Viewer(ViewerMessage::ToggleHelp))
        ));
    }

    #[test]
    fn info_panel_key() {
        assert!(matches!(
            map_press(&ch("i"), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::ToggleInfo))
        ));
    }

    #[test]
    fn escape_maps() {
        assert!(matches!(
            map_press(&Key::Named(Named::Escape), Modifiers::default()),
            Some(Message::Viewer(ViewerMessage::Escape))
        ));
    }

    #[test]
    fn clipboard_and_open_shortcuts() {
        assert!(matches!(
            map_press(&ch("c"), cmd()),
            Some(Message::ContextMenu(ContextMenuMessage::CopyImage))
        ));
        assert!(matches!(
            map_press(&ch("C"), cmd() | Modifiers::SHIFT),
            Some(Message::ContextMenu(ContextMenuMessage::CopyFilePath))
        ));
        assert!(matches!(
            map_press(&ch("n"), cmd()),
            Some(Message::ContextMenu(ContextMenuMessage::OpenNewWindow))
        ));
        assert!(matches!(
            map_press(&ch("o"), cmd()),
            Some(Message::Open(OpenMessage::OpenFile))
        ));
        assert!(matches!(
            map_press(&ch("t"), Modifiers::default()),
            Some(Message::Toolbar(ToolbarMessage::ToggleToolbar))
        ));
        // Bare C must not copy.
        assert!(map_press(&ch("c"), Modifiers::default()).is_none());
        assert!(map_press(&ch("n"), Modifiers::default()).is_none());
    }

    #[test]
    fn frame_step_keys() {
        assert!(matches!(
            map_press(&ch("."), Modifiers::default()),
            Some(Message::VideoControls(VideoMessage::StepFrame(1)))
        ));
        assert!(matches!(
            map_press(&ch(","), Modifiers::default()),
            Some(Message::VideoControls(VideoMessage::StepFrame(-1)))
        ));
    }

    #[test]
    fn unmapped_keys_are_none() {
        assert!(map_press(&ch("q"), Modifiers::default()).is_none());
        assert!(map_press(&ch("f"), cmd()).is_none());
    }
}
