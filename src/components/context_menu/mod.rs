use std::path::PathBuf;

use iced::{Element, Task};

use crate::app::target::{Origin, Target};
use crate::app::update::{copy_image, fire_thumb, push_toast, write, write_text};
use crate::app::{Message as AppMessage, OpenMessage, Shared, TOOLBAR_HEIGHT, Window};
use crate::components::toasts::ToastKind;
use crate::components::{empty, toolbar};
use crate::i18n::fl;
use crate::media::pipeline::{Source, ThumbUrgency};

use header::Details;

#[derive(Debug, Clone)]
pub enum Message {
    /// Open the menu on the image being viewed.
    Show,
    /// Open the menu on a thumbnail.
    ShowFile(Target),
    /// The header's details for the file with this [`Target::key`].
    DetailsRead(PathBuf, Details),
    Dismiss,
    /// The switch in the menu, which leaves it open.
    ToggleToolbar,
    /// A menu item. It carries its file, so nothing that happens between
    /// drawing the menu and the click can redirect it.
    Run(Action, Target),
    /// Shortcuts, acting on [`Window::shortcut_target`].
    CopyImage,
    CopyFilePath,
    OpenNewWindow,
    CopyImageFinished(Result<(), String>),
    OpenLocationFinished(Result<(), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CopyImage,
    CopyFile,
    CopyPath,
    CopyName,
    OpenNewWindow,
    /// Leave the favorites for the folder of the file.
    OpenFolder,
    OpenLocation,
    Properties,
}

/// The file an open menu acts on, and what its header shows.
#[derive(Debug, Clone)]
pub struct MenuFile {
    pub target: Target,
    details: Details,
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
    let details = (file.target.origin == Origin::Thumbnail).then(|| known(win, shared, file));
    let in_favorites = crate::components::favorites::is_open(win);
    let size = widget::menu_size(can_modify, in_favorites, details.is_some());
    let placed = widget::flip_menu_pos(adjusted_pos, size, bounds);
    let toolbar = shared.config.standard.chrome.toolbar;
    widget::context_menu(
        placed,
        toolbar,
        can_modify,
        in_favorites,
        &file.target,
        details,
        &shared.theme(),
    )
}

/// The file's details, with the dimensions its thumbnail brings.
fn known(win: &Window, shared: &Shared, file: &MenuFile) -> Details {
    let thumb = shared.thumbs.peek(&file.target.key());
    let thumb_loading = win
        .viewer()
        .is_some_and(|viewer| viewer.in_flight_thumbs.contains(&file.target.path));
    let details = file.details;
    Details {
        dimensions: details.dimensions.or(thumb.map(|t| t.original_size)),
        loading: details.loading || thumb_loading,
        ..details
    }
}

/// Open the menu on `target` at the cursor.
fn show(win: &mut Window, target: Target, details: Details) {
    win.context_menu_pos = Some(win.last_cursor_pos);
    win.context_menu_file = Some(MenuFile { target, details });
    win.context_menu_switch_held = false;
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
                show(win, target, Details::default());
            }
            Task::none()
        }

        Message::ShowFile(target) => {
            if win.modal.is_some() {
                return Task::none();
            }
            let dimensions = crate::components::gallery::dimensions(win, &target.path);
            let (details, read) = match &target.source {
                Source::Fs => {
                    let key = target.key();
                    let read = header::read(target.path.clone(), dimensions);
                    let read = Task::perform(read, move |details| {
                        AppMessage::ContextMenu(Message::DetailsRead(key.clone(), details))
                    });
                    let loading = Details {
                        dimensions,
                        size: None,
                        loading: true,
                    };
                    (loading, read)
                }
                Source::Archive(index) => {
                    let details = Details {
                        dimensions,
                        size: index.entry_size(&target.path),
                        loading: false,
                    };
                    (details, Task::none())
                }
            };
            // A saved thumbnail has the dimensions of formats the header can't
            // read them from.
            let thumb = match win.viewer_mut().filter(|_| dimensions.is_none()) {
                Some(viewer) => fire_thumb(
                    &shared.pipeline,
                    &mut shared.thumbs,
                    viewer,
                    target.path.clone(),
                    ThumbUrgency::Urgent,
                ),
                None => Task::none(),
            };
            show(win, target, details);
            Task::batch([read, thumb])
        }

        Message::DetailsRead(key, details) => {
            if let Some(file) = &mut win.context_menu_file
                && file.target.key() == key
            {
                file.details = details;
            }
            Task::none()
        }

        Message::Dismiss => {
            win.context_menu_pos = None;
            Task::none()
        }

        Message::ToggleToolbar => {
            win.context_menu_switch_held = true;
            toolbar::update(win, shared, toolbar::Message::ToggleToolbar)
        }

        Message::CopyImage => run_shortcut(win, shared, Action::CopyImage),
        Message::CopyFilePath => run_shortcut(win, shared, Action::CopyPath),
        Message::OpenNewWindow => run_shortcut(win, shared, Action::OpenNewWindow),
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
        Action::OpenNewWindow => {
            return Task::done(AppMessage::Open(OpenMessage::NewWindow(target)));
        }
        Action::OpenFolder => {
            return crate::components::favorites::open_folder(win, shared, target);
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

pub mod header;
mod widget;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{
        archive_source, cache_thumb, clipboard_texts, finish, open_menu_on, viewing_app, write_png,
    };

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

    #[tokio::test]
    async fn the_menu_and_its_shortcut_open_their_file_in_a_new_window() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let item = Message::Run(Action::OpenNewWindow, thumbnail("b.png"));
        for (menu_on, message, expected) in [
            (None, item, "b.png"),
            (None, Message::OpenNewWindow, "a.png"),
            (Some("b.png"), Message::OpenNewWindow, "b.png"),
        ] {
            if let Some(path) = menu_on {
                open_menu_on(&mut app, path);
            }
            let task = update(&mut app.window, &mut app.shared, message);
            assert!(app.window.context_menu_pos.is_none());
            let opened = finish(task).await;
            assert!(matches!(
                opened.as_slice(),
                [AppMessage::Open(OpenMessage::NewWindow(target))]
                    if target.path == std::path::Path::new(expected)
            ));
        }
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

    #[test]
    fn details_for_another_file_are_dropped() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let show = Message::ShowFile(thumbnail("b.png"));
        let _ = update(&mut app.window, &mut app.shared, show);
        let details = Details {
            size: Some(5),
            ..Details::default()
        };
        for (path, expected) in [("a.png", None), ("b.png", Some(5))] {
            let read = Message::DetailsRead(path.into(), details);
            let _ = update(&mut app.window, &mut app.shared, read);
            assert_eq!(app.window.menu_file().unwrap().details.size, expected);
        }
    }

    #[test]
    fn a_loaded_thumbnail_gives_the_dimensions_at_once() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        cache_thumb(&mut app, "b.png", 40, 30);
        let show = Message::ShowFile(thumbnail("b.png"));
        let _ = update(&mut app.window, &mut app.shared, show);
        let file = app.window.menu_file().unwrap();
        let details = known(&app.window, &app.shared, file);
        assert_eq!(details.dimensions, Some((40, 30)));
        assert!(details.loading, "the size is still to come");
    }

    #[test]
    fn an_archive_entry_has_its_size_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = viewing_app(&["one.png"], 0);
        let source = archive_source(&dir, &["one.png"]);
        app.viewer_mut().unwrap().source = source.clone();
        let show = Message::ShowFile(Target::thumbnail(source, "one.png".into()));
        let _ = update(&mut app.window, &mut app.shared, show);
        assert!(app.window.menu_file().unwrap().details.size.unwrap() > 0);
    }

    #[tokio::test]
    async fn the_details_arrive_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_png(&dir, "b.png", 30, 20);
        let mut app = viewing_app(&["a.png"], 0);
        let target = Target::thumbnail(Source::Fs, path);
        let show = Message::ShowFile(target);
        let task = update(&mut app.window, &mut app.shared, show);
        for message in finish(task).await {
            if let AppMessage::ContextMenu(message) = message {
                let _ = update(&mut app.window, &mut app.shared, message);
            }
        }
        let details = app.window.menu_file().unwrap().details;
        assert_eq!(details.dimensions, Some((30, 20)));
        assert!(details.size.is_some());
        assert!(!details.loading);
    }
}
