use std::path::PathBuf;
use std::sync::Arc;

use crate::i18n::fl;
use crate::media::archive::ArchiveIndex;

#[derive(Debug, Clone)]
pub struct DirectoryListing {
    pub files: Vec<PathBuf>,
    pub name_sorted: bool,
    pub watch: Option<Arc<crate::app::folder_watch::FolderWatch>>,
}

#[derive(Debug, Clone)]
pub enum Message {
    FileDropped(PathBuf),
    /// Drop delayed scan/startup completions after closing or starting another open.
    OpenCompleted {
        opening_since: Instant,
        result: Box<Message>,
    },
    DirectoryScanned(PathBuf, bool, Result<DirectoryListing, String>),
    ArchiveScanned(PathBuf, Result<Arc<ArchiveIndex>, String>),
    /// Show an entry of an archive another window has open.
    ArchiveEntry(Arc<ArchiveIndex>, PathBuf),
    /// Open a file in a window of its own. The app opens it, so this never
    /// reaches a window.
    NewWindow(Target),
    /// Initial folder order resolved off-thread, ready to publish to the viewer.
    DirectorySorted {
        start: PathBuf,
        opened_dir: bool,
        files: Vec<PathBuf>,
        watch: Option<Arc<crate::app::folder_watch::FolderWatch>>,
        explorer_active: bool,
        display: crate::config::DisplayConfig,
        opening_since: Instant,
    },
    OpenFile,
    FileDialogResult(Option<PathBuf>),
    CloseFile,
    Quit,
    /// The open folder changed on disk. Trigger a re-scan.
    DirectoryChanged(PathBuf),
    /// A re-scan finished. Reconcile the file list with it.
    DirectoryRescanned(PathBuf, Option<Vec<PathBuf>>),
}
use iced::Task;
use iced::time::Instant;

use crate::app::state::Session;
use crate::app::target::Target;
use crate::app::update::media::replace_files_keeping_pending;
use crate::app::update::{complete_navigation, open_path, open_viewer, push_toast};
use crate::app::{Message as AppMessage, OpenMessage, Shared, Window};
use crate::components::toasts::ToastKind;
use crate::config::AppConfig;
use crate::media::pipeline::Source;
use crate::nav::Nav;
pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::OpenCompleted {
            opening_since,
            result,
        } => {
            if win.opening_since != Some(opening_since) {
                return Task::none();
            }
            update(win, shared, *result)
        }
        Message::FileDropped(path) => {
            #[cfg(windows)]
            {
                win.explorer_source = crate::platform::explorer_sort::foreground_window();
            }
            win.video_waits = false;
            let opening_since = Instant::now();
            win.opening_since = Some(opening_since);
            open_path(
                path,
                &shared.config.standard.display,
                opening_since,
                shared.pipeline.disk(),
            )
        }

        Message::DirectoryScanned(
            start_file,
            opened_dir,
            Ok(DirectoryListing {
                files,
                name_sorted,
                watch,
            }),
        ) => {
            #[cfg(windows)]
            let needs_sort = shared.config.standard.display.explorer_sort;
            #[cfg(not(windows))]
            let needs_sort = false;
            if needs_sort || !name_sorted {
                let opening_since = *win.opening_since.get_or_insert_with(Instant::now);
                return sort_before_open(
                    start_file,
                    opened_dir,
                    files,
                    watch,
                    shared.config.standard.display.clone(),
                    opening_since,
                    #[cfg(windows)]
                    win.explorer_source,
                );
            }
            win.opening_since = None;
            match Nav::new(files, &start_file) {
                Ok(nav) => open_viewer(win, shared, nav, Source::Fs, opened_dir, None, watch),
                Err(e) => push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-open", reason = e.to_string()),
                ),
            }
        }

        Message::DirectorySorted {
            start,
            opened_dir,
            files,
            watch,
            explorer_active,
            display,
            opening_since,
        } => {
            if win.opening_since != Some(opening_since) {
                return Task::none();
            }
            // Another window may have changed the shared preference during detection.
            if super::sorting_changed(&display, &shared.config.standard.display) {
                return sort_before_open(
                    start,
                    opened_dir,
                    files,
                    watch,
                    shared.config.standard.display.clone(),
                    opening_since,
                    #[cfg(windows)]
                    win.explorer_source,
                );
            }
            win.opening_since = None;
            let start = if opened_dir {
                files.first().cloned().unwrap_or(start)
            } else {
                start
            };
            match Nav::new(files, &start) {
                Ok(nav) => open_viewer(
                    win,
                    shared,
                    nav,
                    Source::Fs,
                    opened_dir,
                    Some(explorer_active),
                    watch,
                ),
                Err(e) => push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-open", reason = e.to_string()),
                ),
            }
        }

        Message::DirectoryScanned(_start_file, _opened_dir, Err(err)) => {
            win.opening_since = None;
            push_toast(
                win,
                shared,
                ToastKind::Error,
                fl!("failed-open", reason = err),
            )
        }

        Message::ArchiveScanned(archive_path, Ok(index)) => {
            win.opening_since = None;
            let entries = index.image_entries();
            let start = entries.first().cloned();
            match start.and_then(|s| Nav::new(entries, &s).ok()) {
                Some(nav) => {
                    open_viewer(win, shared, nav, Source::Archive(index), true, None, None)
                }
                None => push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!(
                        "error-empty-archive",
                        archive = archive_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                ),
            }
        }

        Message::ArchiveEntry(index, entry) => {
            win.opening_since = None;
            match Nav::new(index.image_entries(), &entry) {
                Ok(nav) => open_viewer(win, shared, nav, Source::Archive(index), false, None, None),
                Err(e) => push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-open", reason = e.to_string()),
                ),
            }
        }

        Message::NewWindow(_) => Task::none(),

        Message::ArchiveScanned(_archive_path, Err(err)) => {
            win.opening_since = None;
            push_toast(
                win,
                shared,
                ToastKind::Error,
                fl!("failed-open-archive", reason = err),
            )
        }

        Message::OpenFile => {
            win.open_menu = None;
            let extensions = AppConfig::supported_extensions()
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>();
            let (images, archives) = (fl!("filter-images"), fl!("filter-archives"));
            Task::perform(
                async move {
                    let handle = rfd::AsyncFileDialog::new()
                        .add_filter(
                            images,
                            &extensions.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                        )
                        .add_filter(
                            archives,
                            &["zip", "cbz", "tar", "gz", "tgz", "7z", "cb7", "rar", "cbr"],
                        )
                        .pick_file()
                        .await;
                    handle.map(|h| h.path().to_path_buf())
                },
                |path| {
                    AppMessage::Open(match path {
                        Some(path) => OpenMessage::FileDropped(path),
                        None => OpenMessage::FileDialogResult(None),
                    })
                },
            )
        }

        Message::FileDialogResult(Some(path)) => {
            let opening_since = Instant::now();
            win.opening_since = Some(opening_since);
            open_path(
                path,
                &shared.config.standard.display,
                opening_since,
                shared.pipeline.disk(),
            )
        }
        Message::FileDialogResult(None) => Task::none(),

        Message::CloseFile => {
            win.open_menu = None;
            win.opening_since = None;
            win.session = Session::Empty;
            Task::none()
        }

        // Close this window, saving its state including the geometry, same
        // as the OS close button. The process exits when the last window
        // closes (see the daemon's Closed handler).
        Message::Quit => {
            let id = win.id;
            crate::app::update::window::persist_geometry_and_close(win, shared, id)
        }

        Message::DirectoryChanged(dir) => {
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            if !matches!(viewer.source, Source::Fs)
                || viewer.favorites.is_some()
                || viewer.nav.current().parent() != Some(dir.as_path())
            {
                return Task::none();
            }
            viewer.scan_needed.set(true);
            super::navigation::fire_refresh(win, shared, true)
        }

        Message::DirectoryRescanned(dir, files) => {
            let Some(files) = files else {
                return Task::none();
            };
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            // Ignore a scan that arrives after navigating to another folder.
            if !matches!(viewer.source, Source::Fs)
                || viewer.nav.current().parent() != Some(dir.as_path())
            {
                return Task::none();
            }
            if files.is_empty() {
                // Every image in the folder is gone: nothing left to show.
                win.session = Session::Empty;
                return Task::none();
            }
            let select_first = std::mem::take(&mut viewer.resort_to_first);
            // A file may have been fixed on disk; allow the next visit to retry.
            viewer.failed_loads.clear();
            if viewer.nav.files() == files && (!select_first || viewer.nav.cursor() == 0) {
                return Task::none();
            }
            let previous = viewer.nav.current().to_path_buf();
            replace_files_keeping_pending(viewer, files);
            if select_first {
                viewer.nav.set_cursor(0);
            }

            if viewer.nav.current() != previous {
                // The on-screen file was deleted externally and the cursor fell
                // back to the start of the new listing. Move the display onto
                // it too, or the deleted image stays on screen while the footer
                // and filmstrip track the new cursor.
                let cursor = viewer.nav.cursor();
                return complete_navigation(win, shared, cursor, true);
            }
            super::refresh_thumbs(win, shared)
        }
    }
}

/// Keep the previous/empty session visible until the initial order is resolved.
fn sort_before_open(
    start: PathBuf,
    opened_dir: bool,
    files: Vec<PathBuf>,
    watch: Option<Arc<crate::app::folder_watch::FolderWatch>>,
    display: crate::config::DisplayConfig,
    opening_since: Instant,
    #[cfg(windows)] explorer_source: Option<isize>,
) -> Task<AppMessage> {
    Task::perform(
        async move {
            let (files, explorer_active) = match super::navigation::resolve_sort(
                files,
                Source::Fs,
                display.clone(),
                None,
                watch.as_ref().map(|watch| (watch.metadata.clone(), true)),
                #[cfg(windows)]
                super::navigation::ExplorerQuery {
                    source: explorer_source,
                    retry: false,
                },
            )
            .await
            {
                Ok(sorted) => sorted,
                Err(error) => {
                    return Message::OpenCompleted {
                        opening_since,
                        result: Box::new(Message::DirectoryScanned(start, opened_dir, Err(error))),
                    };
                }
            };
            Message::DirectorySorted {
                start,
                opened_dir,
                files,
                watch,
                explorer_active,
                display,
                opening_since,
            }
        },
        AppMessage::Open,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{empty_app, viewing_app};

    #[test]
    fn close_file_empties_the_session() {
        let mut app = viewing_app(&["a.png"], 0);
        let _ = update(&mut app.window, &mut app.shared, Message::CloseFile);
        assert!(matches!(app.window.session, Session::Empty));
    }

    #[test]
    fn quit_persists_this_windows_restore_stack() {
        // The menu Quit saves geometry exactly like the OS close button.
        // The runtime's close() never emits CloseRequested, so Quit has to
        // persist before it closes.
        let mut app = empty_app();
        app.window.restored_size = iced::Size::new(1024.0, 768.0);
        app.window.restored_pos = iced::Point::new(120.0, 80.0);
        app.window.maximized = true;
        let _ = update(&mut app.window, &mut app.shared, Message::Quit);
        assert_eq!(app.shared.config.managed.window.width, 1024.0);
        assert_eq!(app.shared.config.managed.window.height, 768.0);
        assert_eq!(app.shared.config.managed.window.x, Some(120.0));
        assert_eq!(app.shared.config.managed.window.y, Some(80.0));
        assert!(app.shared.config.managed.window.maximized);
    }

    #[cfg(windows)]
    #[test]
    fn cancelling_a_dialog_preserves_the_existing_source_hint() {
        let mut app = empty_app();
        app.window.explorer_source = Some(123);
        let _ = update(&mut app.window, &mut app.shared, Message::OpenFile);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileDialogResult(None),
        );
        assert_eq!(app.window.explorer_source, Some(123));
    }

    #[test]
    fn cancelled_file_dialog_is_a_noop() {
        let mut app = empty_app();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileDialogResult(None),
        );
        assert!(app.window.opening_since.is_none());
    }

    #[test]
    fn open_file_closes_the_menu_and_builds_a_dialog() {
        let mut app = empty_app();
        let _ = update(&mut app.window, &mut app.shared, Message::OpenFile);
        assert!(app.window.open_menu.is_none());
    }

    #[test]
    fn quit_builds_an_exit_task() {
        let mut app = empty_app();
        let _ = update(&mut app.window, &mut app.shared, Message::Quit);
    }

    #[tokio::test]
    async fn file_dropped_marks_the_open_as_in_flight() {
        let mut app = empty_app();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileDropped("x.png".into()),
        );
        assert!(app.window.opening_since.is_some());
    }

    #[tokio::test]
    async fn picked_file_marks_the_open_as_in_flight() {
        let mut app = empty_app();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileDialogResult(Some("x.png".into())),
        );
        assert!(app.window.opening_since.is_some());
    }

    #[test]
    fn rescan_that_drops_the_current_file_moves_the_display() {
        use crate::app::state::DisplayedImage;

        // Viewing b.png, then an external delete removes it from the listing.
        let mut app = viewing_app(&["a.png", "b.png"], 1);
        {
            let v = app.window.viewer_mut().unwrap();
            v.displayed = DisplayedImage::Full {
                original_size: (2, 2),
            };
            v.displayed_path = Some(PathBuf::from("b.png"));
        }
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryRescanned(PathBuf::from(""), Some(vec![PathBuf::from("a.png")])),
        );
        let v = app.viewer().unwrap();
        // The cursor fell back and the display followed it, so the deleted
        // file is no longer what the image area refers to.
        assert_eq!(v.nav.current(), std::path::Path::new("a.png"));
        assert_ne!(
            v.displayed_path.as_deref(),
            Some(std::path::Path::new("b.png"))
        );
        assert!(!matches!(v.displayed, DisplayedImage::Full { .. }));
    }

    #[test]
    fn a_video_the_user_opens_does_not_wait() {
        let mut app = empty_app();
        app.window.video_waits = true;
        let dropped = Message::FileDropped("a.mp4".into());
        let _ = update(&mut app.window, &mut app.shared, dropped);
        assert!(!app.window.video_waits);
    }

    #[test]
    fn rescan_with_no_files_left_empties_the_session() {
        let mut app = viewing_app(&["a.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryRescanned(PathBuf::from(""), Some(vec![])),
        );
        assert!(matches!(app.window.session, Session::Empty));
    }

    #[test]
    fn rescan_remaps_a_pending_move_by_file() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        // Aimed at c.png, which the rescan moves to index 0.
        app.window.viewer_mut().unwrap().pending_nav = Some(2);
        let files = vec![
            PathBuf::from("c.png"),
            PathBuf::from("a.png"),
            PathBuf::from("b.png"),
        ];
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryRescanned(PathBuf::from(""), Some(files)),
        );
        assert_eq!(app.viewer().unwrap().pending_nav, Some(0));
    }

    #[test]
    fn directory_rescanned_reconciles_the_file_list() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        // The synthetic current file's parent is the empty path.
        let files = vec![
            PathBuf::from("a.png"),
            PathBuf::from("b.png"),
            PathBuf::from("c.png"),
        ];
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryRescanned(PathBuf::from(""), Some(files)),
        );
        assert_eq!(app.viewer().unwrap().nav.files().len(), 3);
        // A scan for a different directory is ignored.
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryRescanned(PathBuf::from("elsewhere"), Some(vec![PathBuf::from("z")])),
        );
        assert_eq!(app.viewer().unwrap().nav.files().len(), 3);
    }

    #[tokio::test]
    async fn directory_scanned_opens_a_viewer() {
        let mut app = empty_app();
        app.window.opening_since = Some(iced::time::Instant::now());
        let files = vec![PathBuf::from("a.png"), PathBuf::from("b.png")];
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryScanned(
                "a.png".into(),
                true,
                Ok(DirectoryListing {
                    files,
                    name_sorted: true,
                    watch: None,
                }),
            ),
        );
        assert!(app.window.opening_since.is_none());
        assert!(app.viewer().is_some());
        assert!(!app.viewer().unwrap().resort_to_first);
    }

    #[tokio::test]
    async fn delayed_open_results_cannot_reopen_or_replace_a_newer_open() {
        let mut app = empty_app();
        let old = Instant::now();
        let newer = old + std::time::Duration::from_millis(1);
        let results = [
            Message::FileDialogResult(Some("old.png".into())),
            Message::DirectoryScanned(
                "old.png".into(),
                false,
                Ok(DirectoryListing {
                    files: vec!["old.png".into()],
                    name_sorted: true,
                    watch: None,
                }),
            ),
            Message::ArchiveScanned("old.zip".into(), Err("stale failure".into())),
        ];
        for opening_since in [None, Some(newer)] {
            app.window.opening_since = opening_since;
            for result in &results {
                let _ = update(
                    &mut app.window,
                    &mut app.shared,
                    Message::OpenCompleted {
                        opening_since: old,
                        result: Box::new(result.clone()),
                    },
                );
                assert!(app.viewer().is_none());
                assert_eq!(app.window.opening_since, opening_since);
                assert!(app.window.toasts.is_empty());
            }
        }
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::OpenCompleted {
                opening_since: newer,
                result: Box::new(Message::DirectoryScanned(
                    "new.png".into(),
                    false,
                    Ok(DirectoryListing {
                        files: vec!["new.png".into()],
                        name_sorted: true,
                        watch: None,
                    }),
                )),
            },
        );
        assert_eq!(
            app.viewer().unwrap().nav.current(),
            std::path::Path::new("new.png")
        );
    }

    #[test]
    fn directory_events_share_the_sort_queue() {
        let mut app = viewing_app(&["folder/a.png"], 0);
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        for _ in 0..10 {
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::DirectoryChanged("folder".into()),
            );
        }
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.sort_request.get(), request);
        assert!(viewer.sort_again.get());
    }

    #[test]
    fn manual_open_displays_before_custom_sort_finishes_without_rescanning() {
        let mut app = empty_app();
        app.shared.config.standard.display.sort_desc = true;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryScanned(
                "a.png".into(),
                true,
                Ok(DirectoryListing {
                    files: vec!["a.png".into(), "b.png".into()],
                    name_sorted: true,
                    watch: None,
                }),
            ),
        );
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.current(), std::path::Path::new("a.png"));
        assert_ne!(viewer.sort_request.get(), 0);
        assert!(!viewer.scan_needed.get());
        assert!(app.window.opening_since.is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn explorer_open_waits_for_order_before_creating_the_viewer() {
        for opened_dir in [false, true] {
            let mut app = empty_app();
            app.shared.config.standard.display.explorer_sort = true;
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::DirectoryScanned(
                    "a.png".into(),
                    opened_dir,
                    Ok(DirectoryListing {
                        files: vec!["a.png".into(), "b.png".into()],
                        name_sorted: true,
                        watch: None,
                    }),
                ),
            );
            assert!(app.viewer().is_none());
            let opening_since = app.window.opening_since.unwrap();
            let display = app.shared.config.standard.display.clone();
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::DirectorySorted {
                    start: "a.png".into(),
                    opened_dir,
                    files: vec!["b.png".into(), "a.png".into()],
                    watch: None,
                    explorer_active: true,
                    display,
                    opening_since,
                },
            );
            let viewer = app.viewer().unwrap();
            assert_eq!(
                viewer.nav.files(),
                &[PathBuf::from("b.png"), PathBuf::from("a.png")]
            );
            assert_eq!(
                viewer.nav.current(),
                std::path::Path::new(if opened_dir { "b.png" } else { "a.png" })
            );
            assert!(viewer.explorer_sort_active);
            assert!(!viewer.resort_to_first);
            assert_eq!(viewer.sort_request.get(), 0, "no second sort on open");
            assert!(app.window.opening_since.is_none());
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn initial_sort_rechecks_shared_settings_and_ignores_closed_sessions() {
        let mut app = empty_app();
        let opening_since = Instant::now();
        app.window.opening_since = Some(opening_since);
        let mut display = app.shared.config.standard.display.clone();
        display.explorer_sort = true;
        let completed = Message::DirectorySorted {
            start: "a.png".into(),
            opened_dir: false,
            files: vec!["b.png".into(), "a.png".into()],
            watch: None,
            explorer_active: true,
            display,
            opening_since,
        };
        let _ = update(&mut app.window, &mut app.shared, completed.clone());
        assert!(
            app.viewer().is_none(),
            "stale shared settings must be sorted again"
        );
        let _ = update(&mut app.window, &mut app.shared, Message::CloseFile);
        let _ = update(&mut app.window, &mut app.shared, completed);
        assert!(app.viewer().is_none());
        assert!(app.window.opening_since.is_none());
    }

    #[tokio::test]
    async fn directory_scan_error_clears_progress_and_toasts() {
        let mut app = empty_app();
        app.window.opening_since = Some(iced::time::Instant::now());
        let before = app.window.toasts.len();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DirectoryScanned("a.png".into(), true, Err("nope".into())),
        );
        assert!(app.window.opening_since.is_none());
        assert!(app.window.toasts.len() > before);
    }

    #[tokio::test]
    async fn archive_scan_error_clears_progress_and_toasts() {
        let mut app = empty_app();
        app.window.opening_since = Some(iced::time::Instant::now());
        let before = app.window.toasts.len();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ArchiveScanned("a.zip".into(), Err("bad".into())),
        );
        assert!(app.window.opening_since.is_none());
        assert!(app.window.toasts.len() > before);
    }
}
