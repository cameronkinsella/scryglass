use iced::Task;

use super::target::{Origin, Target};
use super::update::{media, open, window};
use crate::anim::AnimMessage;
use crate::components::{
    context_menu, favorites, filmstrip, folder_panel, gallery, modal, nav_slider, settings, toasts,
    toolbar, video_controls, viewer,
};

#[derive(Debug, Clone)]
pub enum Message {
    Open(open::Message),
    Media(media::Message),
    Viewer(viewer::Message),
    Toolbar(toolbar::Message),
    NavSlider(nav_slider::Message),
    Filmstrip(filmstrip::Message),
    Favorites(favorites::Message),
    FolderPanel(folder_panel::Message),
    Gallery(gallery::Message),
    Modal(modal::Message),
    Settings(settings::Message),
    ContextMenu(context_menu::Message),
    VideoControls(video_controls::Message),
    Window(window::Message),
    Toast(toasts::Message),
    Anim(AnimMessage),
}

/// The daemon-level message. Every per-window [`Message`] is tagged with the
/// window it targets. The rest are window-lifecycle events the runtime feeds
/// back. Component code only ever deals in [`Message`]. The top-level update
/// and view wrap and unwrap the envelope at the boundary.
#[derive(Debug, Clone)]
pub enum Envelope {
    /// A message for the window with this id.
    Win(iced::window::Id, Message),
    /// A window the app requested has finished opening.
    Opened(iced::window::Id),
    /// A window opened from another one, which keeps the focus.
    OpenedBeside {
        id: iced::window::Id,
        from: iced::window::Id,
    },
    /// A window closed. Its state is dropped, and the process exits once the
    /// last one is gone.
    Closed(iced::window::Id),
    /// A later launch forwarded a new window to open: a file path, or None for
    /// a bare relaunch (an empty window).
    Forwarded(Option<std::path::PathBuf>),
    /// The OS asked the running app to open these files (Finder on macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    SystemOpen(Vec<std::path::PathBuf>),
    /// The watched config file changed and reparsed to a new, valid config
    /// (boxed to keep the envelope small).
    ConfigReloaded(Box<crate::config::AppConfig>),
    /// The watched config file changed but no longer parses. Keep the current
    /// settings and warn.
    ConfigInvalid,
    /// The shared video pacing timer fired: tick every playing window.
    VideoTick,
    /// The working-set trim timer fired for this generation (Windows only). A
    /// background-state change since arming bumps the generation, so a
    /// superseded timer no-ops.
    #[cfg(target_os = "windows")]
    TrimWorkingSet(u64),
}

impl Envelope {
    /// Tag a per-window task with the window it belongs to.
    pub(crate) fn wrap(id: iced::window::Id, task: Task<Message>) -> Task<Envelope> {
        task.map(move |message| Envelope::Win(id, message))
    }
}

macro_rules! impl_message_from {
    ($($module:ident => $variant:ident),+ $(,)?) => {
        $(
            impl From<$module::Message> for Message {
                fn from(message: $module::Message) -> Self {
                    Self::$variant(message)
                }
            }
        )+
    };
}

impl_message_from! {
    open => Open,
    media => Media,
    viewer => Viewer,
    toolbar => Toolbar,
    nav_slider => NavSlider,
    filmstrip => Filmstrip,
    favorites => Favorites,
    folder_panel => FolderPanel,
    gallery => Gallery,
    modal => Modal,
    settings => Settings,
    context_menu => ContextMenu,
    video_controls => VideoControls,
    window => Window,
    toasts => Toast,
}

/// Messages a modal dialog suppresses so the keyboard stays in its text input:
/// the viewer, video, and toolbar hotkey actions (but not the passive video
/// tick, nor the input's own RenameInput/Submit, which must still flow).
pub fn is_modal_blocked(msg: &Message) -> bool {
    if let Message::Favorites(message) = msg {
        return !message.is_passive();
    }
    matches!(
        msg,
        Message::Viewer(
            viewer::Message::Next
                | viewer::Message::Prev
                | viewer::Message::NextRepeat
                | viewer::Message::PrevRepeat
                | viewer::Message::First
                | viewer::Message::Last
                | viewer::Message::ZoomStep(_)
                | viewer::Message::ZoomActual
                | viewer::Message::ResetZoom
                | viewer::Message::Rotate(_)
                | viewer::Message::ToggleFullscreen
                | viewer::Message::ToggleInfo
                | viewer::Message::ToggleHelp
        ) | Message::VideoControls(
            video_controls::Message::PlayPause
                | video_controls::Message::NudgeVolume(_)
                | video_controls::Message::ToggleMute
                | video_controls::Message::SeekBy(_)
                | video_controls::Message::StepFrame(_)
        ) | Message::Toolbar(toolbar::Message::ToggleToolbar)
            | Message::ContextMenu(context_menu::Message::OpenNewWindow)
            | Message::Modal(modal::Message::RequestDelete | modal::Message::RequestRename)
            | Message::Gallery(gallery::Message::Toggle)
    )
}

/// Messages that act on the image being viewed or the chrome around it, neither
/// of which is on screen while the gallery is. With a menu open on a photo, the
/// shortcuts act on that one.
pub fn is_gallery_blocked(msg: &Message, menu_open: bool) -> bool {
    let is_behind = |target: &Target| target.origin == Origin::Viewer;
    match msg {
        Message::Viewer(message) => !matches!(
            message,
            viewer::Message::NextReleased
                | viewer::Message::PrevReleased
                | viewer::Message::ToggleFullscreen
                | viewer::Message::ToggleCheckerboard
                | viewer::Message::ToggleHelp
                | viewer::Message::Escape
                | viewer::Message::DragMove(_)
                | viewer::Message::CursorLeft
                | viewer::Message::DragEnd
                | viewer::Message::EdgeExit
        ),
        Message::Toolbar(message) => matches!(
            message,
            toolbar::Message::ToggleZoomMenu
                | toolbar::Message::SetZoomMode(_)
                | toolbar::Message::ToggleNearestNeighbor
                | toolbar::Message::ToggleFilmstrip
                | toolbar::Message::ToggleSlider
        ),
        Message::VideoControls(message) => !matches!(
            message,
            video_controls::Message::Tick | video_controls::Message::Extracted { .. }
        ),
        Message::ContextMenu(message) => match message {
            context_menu::Message::Show | context_menu::Message::ShowFile(_) => true,
            context_menu::Message::CopyImage
            | context_menu::Message::CopyFilePath
            | context_menu::Message::OpenNewWindow => !menu_open,
            context_menu::Message::Run(_, target) => is_behind(target),
            context_menu::Message::Dismiss
            | context_menu::Message::ToggleToolbar
            | context_menu::Message::DetailsRead(..)
            | context_menu::Message::CopyImageFinished(_)
            | context_menu::Message::OpenLocationFinished(_) => false,
        },
        Message::Favorites(message) => {
            !message.is_passive() && !(menu_open && message.uses_menu_file())
        }
        Message::Modal(message) => match message {
            modal::Message::RequestDelete | modal::Message::RequestRename => !menu_open,
            modal::Message::Delete(target) | modal::Message::Rename(target) => is_behind(target),
            _ => false,
        },
        Message::NavSlider(_) => true,
        _ => false,
    }
}

/// Window-system events and periodic polls (focus, minimize checks, resize,
/// move, the decay-stage timers). None of these are the user interacting
/// outside an open menu, so they must never dismiss one.
pub fn is_background_message(msg: &Message) -> bool {
    matches!(msg, Message::Window(w) if !matches!(w, window::Message::CloseRequested(_)))
}

/// Async completions and timer ticks: background events that are never the
/// user interacting, so neither an open toolbar menu nor a context menu may
/// dismiss on them (the CheckMinimize-closes-menu bug class). Shared by
/// [`is_menu_message`] and [`is_context_menu_message`], which add only the
/// arms where the two menus genuinely differ.
fn is_passive_message(msg: &Message) -> bool {
    if let Message::Gallery(message) = msg {
        return message.is_passive();
    }
    if let Message::Favorites(message) = msg {
        return message.is_passive();
    }
    if let Message::FolderPanel(message) = msg {
        return message.is_passive();
    }
    matches!(
        msg,
        Message::Open(
            open::Message::DirectoryScanned(_, _, _)
                | open::Message::DirectorySorted { .. }
                | open::Message::OpenCompleted { .. }
                | open::Message::DirectoryChanged(_)
                | open::Message::DirectoryRescanned(_, _)
                | open::Message::ArchiveScanned(_, _)
                | open::Message::ArchiveEntry(_, _)
                | open::Message::FileDialogResult(_)
        ) | Message::Media(
            media::Message::Decoded { .. }
                | media::Message::TextureReady { .. }
                | media::Message::TileReady { .. }
                | media::Message::TilesSettled { .. }
                | media::Message::ExactReady { .. }
                | media::Message::MintFailed { .. }
                | media::Message::DecodeFailed { .. }
                | media::Message::AnimDecoded { .. }
                | media::Message::ThumbLoaded { .. }
                | media::Message::ThumbPrepared { .. }
                | media::Message::FileSizeProbed(_, _)
                | media::Message::Resorted(_)
                | media::Message::SortCompleted { .. }
                | media::Message::ExifLoaded(_, _)
                | media::Message::PromoteCurrent(_)
                | media::Message::FilesChanged(_)
                | media::Message::FilesSettled(_)
        ) | Message::Toast(toasts::Message::Dismiss(_))
            | Message::Filmstrip(filmstrip::Message::Scrolled(_) | filmstrip::Message::SettleCheck)
            | Message::VideoControls(
                video_controls::Message::Tick | video_controls::Message::Extracted { .. }
            )
            | Message::Anim(_)
            | Message::Viewer(
                viewer::Message::DragMove(_)
                    | viewer::Message::CursorLeft
                    | viewer::Message::NextReleased
                    | viewer::Message::PrevReleased
            )
    )
}

pub fn is_menu_message(msg: &Message) -> bool {
    is_passive_message(msg)
        || matches!(
            msg,
            Message::Toolbar(_)
                | Message::Settings(_)
                | Message::ContextMenu(_)
                | Message::Open(
                    open::Message::OpenFile | open::Message::CloseFile | open::Message::Quit
                )
                | Message::Viewer(
                    // The dropdown opens on a left click and every left release
                    // emits DragEnd, so its own opening release must not close
                    // it. The context menu (right-click) deliberately closes on
                    // a left release instead.
                    viewer::Message::DragEnd
                    // Layout toggles live in the Layout menu, so flipping
                    // them leaves it open like its toolbar siblings.
                    | viewer::Message::ToggleInfo
                    | viewer::Message::ToggleCheckerboard
                )
                | Message::Modal(modal::Message::RequestDelete | modal::Message::RequestRename)
        )
}

pub fn is_context_menu_message(msg: &Message) -> bool {
    if let Message::Favorites(message) = msg
        && message.uses_menu_file()
    {
        return true;
    }
    is_passive_message(msg)
        || matches!(
            msg,
            Message::ContextMenu(_)
                | Message::Toolbar(toolbar::Message::ToggleToolbar)
                | Message::Modal(
                    modal::Message::RequestDelete
                        | modal::Message::RequestRename
                        | modal::Message::Submit
                )
        )
}

/// Whether the user did something with the image, more than move the pointer
/// over it. The gallery tells by itself, since a click can be on an older list.
pub fn is_image_action(msg: &Message) -> bool {
    !is_passive_message(msg)
        && matches!(
            msg,
            Message::Viewer(_)
                | Message::Toolbar(_)
                | Message::NavSlider(_)
                | Message::Filmstrip(_)
                | Message::Favorites(_)
                | Message::Modal(_)
                | Message::ContextMenu(_)
                | Message::VideoControls(_)
        )
        && !matches!(
            msg,
            Message::Viewer(viewer::Message::EdgeEnter(_) | viewer::Message::EdgeExit)
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_blocks_hotkey_actions() {
        assert!(is_modal_blocked(&viewer::Message::Next.into()));
        assert!(is_modal_blocked(&viewer::Message::ZoomStep(1).into()));
        assert!(is_modal_blocked(
            &video_controls::Message::NudgeVolume(0.1).into()
        ));
        assert!(is_modal_blocked(&toolbar::Message::ToggleToolbar.into()));
        assert!(is_modal_blocked(&modal::Message::RequestRename.into()));
        assert!(is_modal_blocked(
            &context_menu::Message::OpenNewWindow.into()
        ));
        // Typing into the field and the passive video tick still flow.
        assert!(!is_modal_blocked(
            &modal::Message::RenameInput("photo.png".to_string()).into()
        ));
        assert!(!is_modal_blocked(&modal::Message::Submit.into()));
        assert!(!is_modal_blocked(&video_controls::Message::Tick.into()));
    }

    #[test]
    fn in_the_gallery_only_what_acts_on_a_photo_gets_through() {
        use context_menu::{Action, Message as Menu};
        let photo = Target::thumbnail(crate::media::pipeline::Source::Fs, "a.png".into());
        let behind = Target {
            origin: Origin::Viewer,
            ..photo.clone()
        };
        let actions = [
            Action::CopyImage,
            Action::CopyFile,
            Action::CopyPath,
            Action::CopyName,
            Action::OpenNewWindow,
            Action::OpenFolder,
            Action::OpenLocation,
            Action::Properties,
        ];
        // An entry carries its file, so it can come after the menu has closed.
        let entries = |target: &Target| {
            let mut entries = vec![
                Message::from(modal::Message::Delete(target.clone())),
                modal::Message::Rename(target.clone()).into(),
            ];
            entries.extend(actions.map(|action| Menu::Run(action, target.clone()).into()));
            entries
        };
        let shortcuts = [
            Message::from(Menu::CopyImage),
            Menu::CopyFilePath.into(),
            Menu::OpenNewWindow.into(),
            modal::Message::RequestDelete.into(),
            modal::Message::RequestRename.into(),
            #[cfg(feature = "favorites")]
            favorites::Message::Toggle.into(),
        ];
        let results = [
            Message::from(Menu::DetailsRead("a.png".into(), Default::default())),
            Menu::OpenLocationFinished(Ok(())).into(),
            Menu::CopyImageFinished(Ok(())).into(),
            Menu::Dismiss.into(),
        ];
        let behind = [
            entries(&behind),
            vec![
                Menu::Show.into(),
                viewer::Message::Next.into(),
                #[cfg(feature = "favorites")]
                favorites::Message::ToggleList.into(),
            ],
        ]
        .concat();
        for menu_open in [false, true] {
            let blocked = |message: &Message| is_gallery_blocked(message, menu_open);
            assert!(!entries(&photo).iter().any(blocked));
            assert!(!results.iter().any(blocked));
            assert!(behind.iter().all(blocked));
            assert!(
                shortcuts
                    .iter()
                    .all(|message| blocked(message) != menu_open)
            );
        }
    }

    #[test]
    fn passive_messages_do_not_close_menus() {
        assert!(is_menu_message(
            &media::Message::TilesSettled { epoch: 0 }.into()
        ));
        assert!(is_menu_message(&toasts::Message::Dismiss(7).into()));
        assert!(is_menu_message(
            &open::Message::FileDialogResult(None).into()
        ));
    }

    #[test]
    fn background_window_events_do_not_close_menus() {
        // The minimize poll and focus changes must never close a menu (the bug
        // where the periodic CheckMinimize self-closed it).
        assert!(is_background_message(
            &window::Message::CheckMinimize.into()
        ));
        assert!(is_background_message(
            &window::Message::Focused(false).into()
        ));
        assert!(is_background_message(
            &window::Message::Resized(iced::Size::new(800.0, 600.0)).into()
        ));
        assert!(!is_menu_message(&window::Message::CheckMinimize.into()));
        // A genuine close request is not background.
        assert!(!is_background_message(
            &window::Message::CloseRequested(iced::window::Id::unique()).into()
        ));
    }

    #[test]
    fn active_viewer_messages_close_menus() {
        assert!(!is_menu_message(&viewer::Message::Next.into()));
        assert!(!is_menu_message(&viewer::Message::Prev.into()));
        assert!(!is_menu_message(&viewer::Message::ScrollZoom(1.0).into()));
        assert!(!is_menu_message(&viewer::Message::ZoomActual.into()));
    }

    #[test]
    fn layout_toggles_keep_the_menu_open() {
        assert!(is_menu_message(&viewer::Message::ToggleInfo.into()));
        assert!(is_menu_message(&viewer::Message::ToggleCheckerboard.into()));
    }

    #[test]
    fn passive_completions_flow_through_both_menu_predicates() {
        // The shared passive set feeds both predicates identically, so a
        // background completion never closes either menu.
        for msg in [
            Message::from(media::Message::TilesSettled { epoch: 0 }),
            Message::from(toasts::Message::Dismiss(1)),
            Message::from(video_controls::Message::Tick),
            Message::from(viewer::Message::CursorLeft),
            Message::from(filmstrip::Message::SettleCheck),
            Message::from(open::Message::FileDialogResult(None)),
        ] {
            assert!(is_passive_message(&msg));
            assert!(is_menu_message(&msg));
            assert!(is_context_menu_message(&msg));
        }
    }

    #[test]
    fn drag_end_keeps_the_dropdown_but_closes_the_context_menu() {
        // Deliberate asymmetry: the dropdown opens on a left click, so the
        // DragEnd from its own opening release must not close it. A left
        // release anywhere does close the (right-click) context menu.
        let msg: Message = viewer::Message::DragEnd.into();
        assert!(is_menu_message(&msg));
        assert!(!is_context_menu_message(&msg));
    }

    #[test]
    fn file_menu_actions_keep_the_dropdown_but_close_the_context_menu() {
        for msg in [
            Message::from(open::Message::OpenFile),
            Message::from(open::Message::CloseFile),
            Message::from(viewer::Message::ToggleInfo),
        ] {
            assert!(is_menu_message(&msg));
            assert!(!is_context_menu_message(&msg));
        }
    }

    #[test]
    fn context_menu_keeps_its_own_flow_and_passive_updates() {
        assert!(is_context_menu_message(
            &context_menu::Message::CopyFilePath.into()
        ));
        assert!(is_context_menu_message(
            &context_menu::Message::CopyImage.into()
        ));
        assert!(is_context_menu_message(
            &media::Message::TilesSettled { epoch: 0 }.into()
        ));
        // Window-system events are background, not context-menu messages, but
        // still must not close the context menu.
        assert!(is_background_message(
            &window::Message::Resized(iced::Size::new(800.0, 600.0)).into()
        ));
    }

    #[test]
    fn non_context_actions_close_context_menu() {
        assert!(!is_context_menu_message(&viewer::Message::Next.into()));
        assert!(!is_context_menu_message(
            &toolbar::Message::ToggleZoomMenu.into()
        ));
        assert!(!is_context_menu_message(&settings::Message::Open.into()));
    }
}
