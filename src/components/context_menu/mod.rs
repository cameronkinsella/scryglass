#[derive(Debug, Clone)]
pub enum Message {
    Show,
    Dismiss,
    CopyImage,
    CopyImageFinished(Result<(), String>),
    CopyFile,
    CopyFilePath,
    CopyFilename,
    OpenImageLocation,
    OpenImageLocationFinished(Result<(), String>),
    ImageProperties,
}
use iced::{Element, Task};

use crate::app::state::DisplayedImage;
use crate::app::update::{copy_bitmap, copy_rgba_bitmap, push_toast};
use crate::app::{ContextMenuMessage, Message as AppMessage, Shared, TOOLBAR_HEIGHT, Window};
use crate::components::empty;
use crate::components::toasts::ToastKind;
use crate::i18n::fl;
use crate::media::pipeline::Source;

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let Some(pos) = win.context_menu_pos else {
        return empty();
    };
    let toolbar_offset = if shared.config.standard.chrome.toolbar && !win.fullscreen {
        TOOLBAR_HEIGHT
    } else {
        0.0
    };
    let adjusted_pos = iced::Point::new(pos.x, pos.y - toolbar_offset);
    let bounds = iced::Size::new(
        win.window_size.width,
        win.window_size.height - toolbar_offset,
    );
    let can_modify = !shared.config.standard.files.read_only
        && win.viewer().is_some_and(|v| matches!(v.source, Source::Fs));
    let placed = widget::flip_menu_pos(adjusted_pos, widget::menu_size(can_modify), bounds);
    widget::context_menu(placed, shared.config.standard.chrome.toolbar, can_modify)
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::CopyImageFinished(result) => match result {
            Ok(()) => push_toast(win, shared, ToastKind::Info, fl!("copied-image")),
            Err(e) => push_toast(
                win,
                shared,
                ToastKind::Error,
                fl!("failed-copy", reason = e),
            ),
        },

        Message::Show => {
            win.context_menu_pos = Some(win.last_cursor_pos);
            Task::none()
        }

        Message::Dismiss => {
            win.context_menu_pos = None;
            Task::none()
        }

        Message::CopyImage => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            let turns = viewer.rotation;
            // Copy the displayed pixels as a real bitmap (works for any
            // source), turned as the view is. Video grabs its current frame off the UI thread.
            let task = match &viewer.displayed {
                // The still owns no pixels. Copy the store's full-res source.
                DisplayedImage::Full { .. } => {
                    let key =
                        crate::media::store::ImageKey::new(&viewer.source, viewer.nav.current());
                    shared.store.ram(&key).map(|ram| {
                        tokio::task::spawn_blocking(move || copy_bitmap(&ram.handle, turns))
                    })
                }
                DisplayedImage::Animated { .. } => viewer
                    .anim_player
                    .current_handle()
                    .map(|handle| tokio::task::spawn_blocking(move || copy_bitmap(&handle, turns))),
                DisplayedImage::Video { .. } => viewer.video.frame.clone().map(|frame| {
                    tokio::task::spawn_blocking(move || {
                        let (w, h, rgba) = frame.to_rgba();
                        copy_rgba_bitmap(w, h, rgba.into(), frame.rotation + turns)
                    })
                }),
                DisplayedImage::None
                | DisplayedImage::Placeholder(_)
                | DisplayedImage::Error(_) => None,
            };
            let Some(task) = task else {
                return push_toast(win, shared, ToastKind::Info, fl!("still-loading"));
            };
            Task::perform(
                async move { task.await.map_err(|e| e.to_string()).and_then(|r| r) },
                |result| AppMessage::ContextMenu(ContextMenuMessage::CopyImageFinished(result)),
            )
        }

        Message::CopyFile => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            let path = viewer.current_disk_path();
            let copy = Task::future(async move {
                crate::platform::copy_file_to_clipboard(&path);
            })
            .discard();
            Task::batch([
                copy,
                push_toast(win, shared, ToastKind::Info, fl!("copied-file")),
            ])
        }

        Message::CopyFilePath => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            let path_str = match &viewer.source {
                Source::Fs => viewer.nav.current().to_string_lossy().to_string(),
                Source::Archive(index) => format!(
                    "{}/{}",
                    index.archive_path.display(),
                    viewer.nav.current().display()
                ),
            };
            Task::batch([
                iced::clipboard::write(path_str),
                push_toast(win, shared, ToastKind::Info, fl!("copied-path")),
            ])
        }

        Message::CopyFilename => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            let name = viewer
                .nav
                .current()
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            Task::batch([
                iced::clipboard::write(name),
                push_toast(win, shared, ToastKind::Info, fl!("copied-filename")),
            ])
        }

        Message::OpenImageLocation => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            Task::perform(
                crate::platform::reveal_in_file_manager(viewer.current_disk_path()),
                |result| {
                    AppMessage::ContextMenu(ContextMenuMessage::OpenImageLocationFinished(
                        result.map_err(|e| e.to_string()),
                    ))
                },
            )
        }

        Message::OpenImageLocationFinished(result) => match result {
            Ok(()) => Task::none(),
            Err(e) => push_toast(
                win,
                shared,
                ToastKind::Error,
                fl!("failed-open", reason = e),
            ),
        },

        Message::ImageProperties => {
            win.context_menu_pos = None;
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            crate::platform::show_properties(&viewer.current_disk_path());
            Task::none()
        }
    }
}
mod widget;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::viewing_app;

    #[test]
    fn show_places_the_menu_at_the_cursor() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.last_cursor_pos = iced::Point::new(12.0, 34.0);
        let _ = update(&mut app.window, &mut app.shared, Message::Show);
        assert!(app.window.context_menu_pos == Some(iced::Point::new(12.0, 34.0)));
    }

    #[test]
    fn dismiss_hides_the_menu() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        let _ = update(&mut app.window, &mut app.shared, Message::Dismiss);
        assert!(app.window.context_menu_pos.is_none());
    }

    #[test]
    fn open_image_location_leaves_the_file_manager_to_a_task() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        // Never run the task, it would open a real file manager window.
        let task = update(&mut app.window, &mut app.shared, Message::OpenImageLocation);
        assert!(app.window.context_menu_pos.is_none());
        assert_eq!(task.units(), 1);
    }

    #[tokio::test]
    async fn open_image_location_finished_toasts_only_on_failure() {
        let mut app = viewing_app(&["a.png"], 0);
        let mut finish = |result| {
            let message = Message::OpenImageLocationFinished(result);
            let _ = update(&mut app.window, &mut app.shared, message);
            app.window.toasts.clone()
        };
        assert!(finish(Ok(())).is_empty());
        let toasts = finish(Err("nope".into()));
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].kind, ToastKind::Error);
        assert!(toasts[0].text.contains("nope"));
    }

    // push_toast schedules a tokio timer, so this needs a runtime in scope.
    #[tokio::test]
    async fn copy_image_while_loading_reports_it_and_closes_the_menu() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        let _ = update(&mut app.window, &mut app.shared, Message::CopyImage);
        assert!(app.window.context_menu_pos.is_none());
        assert_eq!(app.window.toasts.len(), 1);
    }

    #[tokio::test]
    async fn copy_image_finished_toasts_on_success_and_failure() {
        let mut app = viewing_app(&["a.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::CopyImageFinished(Ok(())),
        );
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::CopyImageFinished(Err("nope".into())),
        );
        assert_eq!(app.window.toasts.len(), 2);
    }

    #[tokio::test]
    async fn copy_file_path_closes_the_menu_and_toasts() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        let _ = update(&mut app.window, &mut app.shared, Message::CopyFilePath);
        assert!(app.window.context_menu_pos.is_none());
        assert!(!app.window.toasts.is_empty());
    }

    #[tokio::test]
    async fn copy_filename_closes_the_menu_and_toasts() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        let _ = update(&mut app.window, &mut app.shared, Message::CopyFilename);
        assert!(app.window.context_menu_pos.is_none());
        assert!(!app.window.toasts.is_empty());
    }

    #[tokio::test]
    async fn copy_file_closes_the_menu_and_toasts() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        let _ = update(&mut app.window, &mut app.shared, Message::CopyFile);
        assert!(app.window.context_menu_pos.is_none());
        assert!(!app.window.toasts.is_empty());
    }
}
