use iced::{Element, Task};

use crate::app::target::Target;
use crate::app::update::{copy_image, push_toast, write, write_text};
use crate::app::{Message as AppMessage, Shared, TOOLBAR_HEIGHT, Window};
use crate::components::empty;
use crate::components::toasts::ToastKind;
use crate::i18n::fl;

#[derive(Debug, Clone)]
pub enum Message {
    /// Open the menu on the image being viewed.
    Show,
    /// Open the menu on a thumbnail.
    ShowFile(Target),
    Dismiss,
    /// A menu item. It carries its file, so nothing that happens between
    /// drawing the menu and the click can redirect it.
    Run(Action, Target),
    /// Shortcuts, acting on [`Window::shortcut_target`].
    CopyImage,
    CopyFilePath,
    CopyImageFinished(Result<(), String>),
    OpenLocationFinished(Result<(), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CopyImage,
    CopyFile,
    CopyPath,
    CopyName,
    OpenLocation,
    Properties,
}

/// The file an open menu acts on.
#[derive(Debug, Clone)]
pub struct MenuFile {
    pub target: Target,
}

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let (Some(pos), Some(file)) = (win.context_menu_pos, win.menu_file()) else {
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
    let can_modify = !shared.config.standard.files.read_only && file.target.is_fs();
    let size = widget::menu_size(can_modify);
    let placed = widget::flip_menu_pos(adjusted_pos, size, bounds);
    let toolbar = shared.config.standard.chrome.toolbar;
    widget::context_menu(placed, toolbar, can_modify, &file.target)
}

/// Open the menu on `target` at the cursor.
fn show(win: &mut Window, target: Target) {
    win.context_menu_pos = Some(win.last_cursor_pos);
    win.context_menu_file = Some(MenuFile { target });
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

        Message::OpenLocationFinished(result) => match result {
            Ok(()) => Task::none(),
            Err(e) => push_toast(
                win,
                shared,
                ToastKind::Error,
                fl!("failed-open", reason = e),
            ),
        },

        Message::Show => {
            if let Some(target) = win.current_target() {
                show(win, target);
            }
            Task::none()
        }

        Message::ShowFile(target) => {
            if win.modal.is_some() {
                return Task::none();
            }
            show(win, target);
            Task::none()
        }

        Message::Dismiss => {
            win.context_menu_pos = None;
            Task::none()
        }

        Message::CopyImage => run_shortcut(win, shared, Action::CopyImage),
        Message::CopyFilePath => run_shortcut(win, shared, Action::CopyPath),
        Message::Run(action, target) => run(win, shared, action, target),
    }
}

fn run_shortcut(win: &mut Window, shared: &mut Shared, action: Action) -> Task<AppMessage> {
    match win.shortcut_target() {
        Some(target) => run(win, shared, action, target),
        None => Task::none(),
    }
}

fn run(win: &mut Window, shared: &mut Shared, action: Action, target: Target) -> Task<AppMessage> {
    win.context_menu_pos = None;
    let (copy, copied) = match action {
        Action::CopyImage => return copy_image(win, shared, target),
        Action::OpenLocation => {
            return Task::perform(
                crate::platform::reveal_in_file_manager(target.disk_path()),
                |result| {
                    let result = result.map_err(|e| e.to_string());
                    AppMessage::ContextMenu(Message::OpenLocationFinished(result))
                },
            );
        }
        Action::Properties => {
            crate::platform::show_properties(&target.disk_path());
            return Task::none();
        }
        Action::CopyFile => {
            let path = target.disk_path();
            let copy = write(shared.copies.claim(), move || {
                crate::platform::copy_file_to_clipboard(&path);
                Ok(())
            });
            (copy.discard(), fl!("copied-file"))
        }
        Action::CopyPath => (
            write_text(shared.copies.claim(), target.full_path()),
            fl!("copied-path"),
        ),
        Action::CopyName => (
            write_text(shared.copies.claim(), target.name()),
            fl!("copied-filename"),
        ),
    };
    Task::batch([copy, push_toast(win, shared, ToastKind::Info, copied)])
}

mod widget;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{clipboard_texts, open_menu_on, viewing_app};
    use crate::media::pipeline::Source;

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
        let run = Message::Run(Action::OpenLocation, thumbnail("b.png"));
        let task = update(&mut app.window, &mut app.shared, run);
        assert!(app.window.context_menu_pos.is_none());
        assert_eq!(task.units(), 1);
    }

    #[tokio::test]
    async fn open_image_location_finished_toasts_only_on_failure() {
        let mut app = viewing_app(&["a.png"], 0);
        let mut finish = |result| {
            let message = Message::OpenLocationFinished(result);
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
    async fn copying_a_file_closes_the_menu_and_toasts() {
        use iced::futures::StreamExt;
        for (action, text) in [
            // Never run the task, it would replace the real clipboard.
            (Action::CopyFile, None),
            (Action::CopyPath, Some("photos/b.png")),
            (Action::CopyName, Some("b.png")),
        ] {
            let mut app = viewing_app(&["photos/a.png", "photos/b.png"], 0);
            open_menu_on(&mut app, "photos/b.png");
            let target = app.window.shortcut_target().unwrap();
            let run = Message::Run(action, target);
            let task = update(&mut app.window, &mut app.shared, run);
            assert!(app.window.context_menu_pos.is_none());
            assert_eq!(app.window.toasts.len(), 1);
            if let Some(text) = text {
                assert_eq!(clipboard_texts(task).next().await.as_deref(), Some(text));
            }
        }
    }

    fn thumbnail(path: &str) -> Target {
        Target::thumbnail(Source::Fs, path.into())
    }

    #[test]
    fn a_menu_keeps_its_file_when_the_image_changes() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        let show = Message::ShowFile(thumbnail("b.png"));
        let _ = update(&mut app.window, &mut app.shared, show);
        app.viewer_mut().unwrap().nav.set_cursor(2);
        let target = &app.window.menu_file().unwrap().target;
        assert_eq!(target.path, std::path::Path::new("b.png"));
    }

    #[test]
    fn a_dialog_keeps_thumbnails_from_opening_a_menu() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.modal = Some(crate::app::Modal::Settings);
        let show = Message::ShowFile(thumbnail("b.png"));
        let _ = update(&mut app.window, &mut app.shared, show);
        assert!(app.window.context_menu_pos.is_none());
    }
}
