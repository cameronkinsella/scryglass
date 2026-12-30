use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum Message {
    /// Shortcuts, acting on [`Window::shortcut_target`].
    RequestDelete,
    RequestRename,
    Delete(Target),
    Rename(Target),
    ConfirmDeleteNow,
    DeleteFinished(PathBuf, Result<(), String>, Option<VideoResume>),
    /// The true format of the file being renamed.
    FormatSniffed(PathBuf, Option<FileFormat>),
    RenameInput(String),
    CommitRename,
    RenameFinished(PathBuf, PathBuf, Result<(), String>, Option<VideoResume>),
    Submit,
    Cancel,
}

/// How to resume a video torn down to free its file for a rename or delete:
/// the session's own suspend memo, shared so completion messages stay Clone.
#[derive(Clone)]
pub struct VideoResume(Arc<crate::video::SuspendedVideo>);

impl fmt::Debug for VideoResume {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoResume").finish_non_exhaustive()
    }
}

use iced::{Element, Task};

use crate::app::state::Session;
use crate::app::target::Target;
use crate::app::update::media::replace_files_keeping_pending;
use crate::app::update::{
    allow_file_op, change_file, complete_navigation, fire_delete, fire_load, purge_disk_thumbs,
    push_toast, refresh_thumbs, rename_file, validate_rename,
};
use crate::app::{Message as AppMessage, Modal, Shared, Window};
use crate::components::empty;
use crate::components::toasts::ToastKind;
use crate::i18n::fl;
use crate::media::FileFormat;
use crate::media::pipeline::{Source, thumb_key};
use crate::media::store::ImageKey;

pub(crate) fn view<'a>(win: &'a Window, _shared: &'a Shared) -> Element<'a, AppMessage> {
    match &win.modal {
        Some(Modal::ConfirmDelete(target)) => {
            widget::confirm_delete(&target.name()).map(AppMessage::Modal)
        }
        Some(Modal::Rename { input, format, .. }) => {
            let warning = format.and_then(|f| rename_warning(input, f));
            widget::rename_dialog(win.id, input, warning.as_deref()).map(AppMessage::Modal)
        }
        _ => empty(),
    }
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::RequestDelete => match win.shortcut_target() {
            Some(target) => update(win, shared, Message::Delete(target)),
            None => Task::none(),
        },

        Message::RequestRename => match win.shortcut_target() {
            Some(target) => update(win, shared, Message::Rename(target)),
            None => Task::none(),
        },

        Message::Delete(target) => {
            win.context_menu_pos = None;
            if let Err(refusal) = allow_file_op(win, shared, &target) {
                return refusal;
            }
            if shared.config.standard.files.confirm_delete {
                win.modal = Some(Modal::ConfirmDelete(target));
                Task::none()
            } else {
                let resume = take_open_video(win, &target.path);
                fire_delete(win, shared, target.path, resume)
            }
        }

        Message::ConfirmDeleteNow => {
            let Some(Modal::ConfirmDelete(target)) = win.modal.take() else {
                return Task::none();
            };
            let resume = take_open_video(win, &target.path);
            fire_delete(win, shared, target.path, resume)
        }

        Message::DeleteFinished(path, result, resume) => match result {
            Err(e) => {
                // Deletion failed, so put the torn-down video back as it was,
                // unless navigation moved on meanwhile. Resuming then
                // would paint the old video over the file now on screen.
                if let Some(resume) = resume
                    && win.viewer().is_some_and(|v| v.nav.current() == path)
                {
                    resume_video(win, resume);
                }
                push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-delete", reason = e),
                )
            }
            Ok(()) => {
                let purge = Task::batch([
                    purge_disk_thumbs(&shared.pipeline, vec![path.clone()]),
                    crate::components::gallery::purge(shared, path.clone()),
                ]);
                shared.thumbs.remove(&thumb_key(&Source::Fs, &path));
                let toast = push_toast(win, shared, ToastKind::Info, fl!("moved-to-bin"));
                let done = Task::batch([purge, toast]);
                let Some(viewer) = win.viewer_mut() else {
                    return done;
                };
                viewer.cache.remove(&path);
                viewer.anim_player.remove(&path);
                viewer.failed_thumbs.remove(&path);
                viewer.prepared_thumbs.remove(&path);
                viewer.failed_loads.remove(&path);

                if viewer.nav.current() != path {
                    // Leave the image being viewed alone, with its zoom,
                    // rotation and playback.
                    let mut files = viewer.nav.files().to_vec();
                    files.retain(|file| *file != path);
                    if files.len() == viewer.nav.len() {
                        return done;
                    }
                    replace_files_keeping_pending(viewer, files);
                    return Task::batch([done, refresh_thumbs(win, shared)]);
                }
                if !viewer.nav.remove(&path) {
                    win.session = Session::Empty;
                    return done;
                }
                let cursor = viewer.nav.cursor();
                Task::batch([done, complete_navigation(win, shared, cursor, true)])
            }
        },

        Message::Rename(target) => {
            win.context_menu_pos = None;
            if let Err(refusal) = allow_file_op(win, shared, &target) {
                return refusal;
            }
            let input = target.name();
            let sniff = sniff_file_format(target.path.clone());
            // Preselect the name but not the extension, so a quick retype keeps
            // the extension. Whole-field select when there's nothing to protect.
            let id = widget::rename_input_id(win.id);
            let select = match name_stem_len(&input) {
                Some(len) => iced::widget::operation::select_range(id.clone(), 0, len),
                None => iced::widget::operation::select_all(id.clone()),
            };
            win.modal = Some(Modal::Rename {
                target,
                input,
                format: None,
            });
            Task::batch([iced::widget::operation::focus(id), select, sniff])
        }

        Message::FormatSniffed(path, sniffed) => {
            if let Some(Modal::Rename { target, format, .. }) = &mut win.modal
                && target.path == path
            {
                *format = sniffed;
            }
            Task::none()
        }

        Message::RenameInput(text) => {
            if let Some(Modal::Rename { input, .. }) = &mut win.modal {
                *input = text;
            }
            Task::none()
        }

        Message::CommitRename => {
            let Some(Modal::Rename { target, input, .. }) = &win.modal else {
                return Task::none();
            };
            let name = match validate_rename(input) {
                Ok(name) => name,
                Err(e) => return push_toast(win, shared, ToastKind::Error, e),
            };
            let old = target.path.clone();
            let new = old.parent().unwrap_or(Path::new("")).join(name);
            win.modal = None;
            if new == old {
                return Task::none();
            }
            // Renaming the open video means FFmpeg is holding its file handle,
            // so tear the session down (remembering how to resume) first.
            let resume = take_open_video(win, &old);
            let (from, to) = (old.clone(), new.clone());
            Task::perform(
                change_file(from, move |from| rename_file(from, &to)),
                move |result| AppMessage::Modal(Message::RenameFinished(old, new, result, resume)),
            )
        }

        Message::RenameFinished(old, new, result, resume) => match result {
            Err(e) => {
                // The rename failed, so put the torn-down video back as it
                // was, unless navigation moved on meanwhile.
                if let Some(resume) = resume
                    && win.viewer().is_some_and(|v| v.nav.current() == old)
                {
                    resume_video(win, resume);
                }
                push_toast(
                    win,
                    shared,
                    ToastKind::Error,
                    fl!("failed-rename", reason = e),
                )
            }
            Ok(()) => {
                let purge = Task::batch([
                    purge_disk_thumbs(&shared.pipeline, vec![old.clone()]),
                    crate::components::gallery::renamed(win, shared, &old, &new),
                ]);
                if let Some(thumb) = shared.thumbs.remove(&thumb_key(&Source::Fs, &old)) {
                    let cost = thumb.byte_cost();
                    let key = thumb_key(&Source::Fs, &new);
                    shared.thumbs.insert(key, thumb, cost);
                }
                let (window, viewport) = (win.id, win.viewport_size);
                let mut tasks = vec![purge];
                if let Some(viewer) = win.viewer_mut() {
                    viewer.nav.rename(&old, new.clone());
                    // Carry the store lease to the new path so the on-screen image
                    // stays resident across the rename (it still points at the same
                    // pixels until a fresh decode under the new name). The entry
                    // rekeys with it, or a later evict and restore would re-decode
                    // the old, vanished path and wedge on the blur.
                    if let Some(mut lease) = viewer.cache.remove(&old) {
                        let new_key = ImageKey::new(&Source::Fs, &new);
                        shared.store.rename(&mut lease, new_key, new.clone());
                        let want = lease.want();
                        viewer.cache.insert(new.clone(), lease);
                        // Starts over a load the rename interrupted.
                        tasks.push(fire_load(
                            window,
                            &mut shared.store,
                            &shared.pipeline,
                            viewer,
                            new.clone(),
                            want,
                            viewport,
                        ));
                    }
                    viewer.anim_player.remove(&old);
                    viewer.failed_loads.remove(&old);
                    viewer.prepared_thumbs.remove(&old);
                    if viewer.displayed_path.as_deref() == Some(&*old) {
                        viewer.displayed_path = Some(new.clone());
                    }
                    if let Some((p, _)) = &mut viewer.exif
                        && *p == old
                    {
                        *p = new.clone();
                    }
                }

                let refresh = rename_refresh(
                    crate::video::is_video(&old),
                    crate::video::is_video(&new),
                    resume.is_some(),
                );
                match refresh {
                    // Still a video: resume it on the new file at its position,
                    // unless navigation moved on while the rename ran.
                    RenameRefresh::Resume => {
                        if let Some(resume) = resume
                            && win.viewer().is_some_and(|v| v.nav.current() == new)
                        {
                            resume_video_at(win, resume, new);
                        }
                    }
                    // The rename crossed the image/video line, so reload the
                    // file to show or hide the player and its controls, if it
                    // is the one being viewed.
                    RenameRefresh::Reload => {
                        if let Some(nav) = win.viewer().map(|v| &v.nav)
                            && nav.current() == new
                        {
                            let cursor = nav.cursor();
                            tasks.push(complete_navigation(win, shared, cursor, true));
                        }
                    }
                    RenameRefresh::Keep => {}
                }
                Task::batch(tasks)
            }
        },

        Message::Submit => match &win.modal {
            Some(Modal::ConfirmDelete(_)) => update(win, shared, Message::ConfirmDeleteNow),
            Some(Modal::Rename { .. }) => update(win, shared, Message::CommitRename),
            Some(Modal::Settings) => update(win, shared, Message::Cancel),
            None if win.gallery_open() && win.menu_file().is_none() => Task::none(),
            None => {
                let target = win.shortcut_target();
                win.context_menu_pos = None;
                match target {
                    Some(target) => crate::components::favorites::open_folder(win, shared, target),
                    None => Task::none(),
                }
            }
        },

        Message::Cancel => {
            win.modal = None;
            Task::none()
        }
    }
}

/// If `path` is the open video, drop its session (releasing the file handle)
/// and return the memo to resume it once the file operation finishes.
fn take_open_video(win: &mut Window, path: &Path) -> Option<VideoResume> {
    let viewer = win.viewer_mut()?;
    let session = viewer.video.session.as_ref()?;
    if session.path != *path {
        return None;
    }
    let memo = session.suspend(session.playing);
    viewer.video.session = None;
    Some(VideoResume(Arc::new(memo)))
}

/// Reopen a torn-down video from its suspend memo, at its saved position.
fn resume_video(win: &mut Window, resume: VideoResume) {
    let Some(viewer) = win.viewer_mut() else {
        return;
    };
    viewer.video.session = Some(crate::video::VideoSession::resume(&resume.0));
}

/// Reopen a torn-down video whose file was renamed, resuming at its saved
/// position under the new `path`. The memo carries the known duration, temp
/// guard, hardware choice, and pause state forward.
fn resume_video_at(win: &mut Window, resume: VideoResume, path: PathBuf) {
    let Some(viewer) = win.viewer_mut() else {
        return;
    };
    viewer.video.session = Some(crate::video::VideoSession::resume_at(&resume.0, path));
}

/// How the view should react to a successful rename.
#[derive(Debug, PartialEq, Eq)]
enum RenameRefresh {
    /// The open video kept a video name. Resume it at its saved position.
    Resume,
    /// The rename crossed the image/video line. Reload to match the new kind.
    Reload,
    /// Same kind on both sides, so the current display already fits.
    Keep,
}

/// Decide how to refresh after a rename. A video that stays a video resumes in
/// place. A rename that flips image to video (or back) reloads so the player
/// and its controls appear or disappear without a manual navigation.
fn rename_refresh(old_is_video: bool, new_is_video: bool, had_open_video: bool) -> RenameRefresh {
    if had_open_video && new_is_video {
        RenameRefresh::Resume
    } else if old_is_video != new_is_video {
        RenameRefresh::Reload
    } else {
        RenameRefresh::Keep
    }
}

/// Where the name ends and the extension begins, so the rename field can
/// preselect just the name. `None` when there's no extension to leave alone.
fn name_stem_len(name: &str) -> Option<usize> {
    let path = Path::new(name);
    path.extension()?;
    Some(path.file_stem()?.to_str()?.chars().count())
}

/// Read a file's leading bytes and sniff its real format for the rename hint.
fn sniff_file_format(path: PathBuf) -> Task<AppMessage> {
    let sniff = |path: &Path| {
        use std::io::Read;
        let mut magic = [0u8; 16];
        let mut file = std::fs::File::open(path).ok()?;
        let read = file.read(&mut magic).ok()?;
        let magic = &magic[..read];
        crate::media::sniff_format(magic).or_else(|| crate::media::sniff_video(magic))
    };
    Task::future(async move {
        let file = path.clone();
        let format = tokio::task::spawn_blocking(move || sniff(&file)).await;
        AppMessage::Modal(Message::FormatSniffed(path, format.ok().flatten()))
    })
}

/// A note for the rename dialog when the typed extension would mislabel the
/// file (naming a PNG ".jpg", say). `None` when the extension fits or is absent.
fn rename_warning(name: &str, format: FileFormat) -> Option<String> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    if format.extensions.contains(&ext.as_str()) {
        return None;
    }
    Some(fl!(
        "rename-mismatch",
        extension = ext,
        format = format.label
    ))
}

mod widget;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::app::MediaMessage;
    use crate::app::state::DisplayedImage;
    #[cfg(all(windows, feature = "video"))]
    use crate::app::test_support::ThumbnailRead;
    use crate::app::test_support::{
        TestApp, archive_source, empty_app, finish, open_menu_on, viewing_app, write_png,
    };
    use crate::app::update::{NavTarget, navigate};
    use crate::media::store::Tier;

    fn target(path: &str) -> Target {
        Target::thumbnail(Source::Fs, path.into())
    }

    /// Run a message and everything it leads to within the dialog.
    async fn settle(app: &mut TestApp, message: Message) {
        let mut messages = vec![message];
        while let Some(message) = messages.pop() {
            let task = update(&mut app.window, &mut app.shared, message);
            let results = finish(task).await.into_iter();
            messages.extend(results.filter_map(|result| match result {
                AppMessage::Modal(message) => Some(message),
                _ => None,
            }));
        }
    }

    #[test]
    fn rename_input_updates_the_dialog_text() {
        let mut app = empty_app();
        app.window.modal = Some(Modal::Rename {
            target: target("old"),
            input: "old".into(),
            format: None,
        });
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameInput("new".into()),
        );
        assert!(
            matches!(&app.window.modal, Some(Modal::Rename { input, .. }) if input.as_str() == "new")
        );
    }

    #[test]
    fn cancel_closes_the_modal() {
        let mut app = empty_app();
        app.window.modal = Some(Modal::Settings);
        let _ = update(&mut app.window, &mut app.shared, Message::Cancel);
        assert!(app.window.modal.is_none());
    }

    #[test]
    fn request_rename_opens_the_dialog_with_the_current_name() {
        let mut app = viewing_app(&["photo.png", "b.png"], 0);
        app.shared.config.standard.files.read_only = false;
        let _ = update(&mut app.window, &mut app.shared, Message::RequestRename);
        assert!(
            matches!(&app.window.modal, Some(Modal::Rename { input, .. }) if input.as_str() == "photo.png")
        );
    }

    #[test]
    fn rename_warning_flags_video_renamed_to_an_image() {
        let mp4 = crate::media::FileFormat {
            label: "MP4",
            extensions: &["mp4", "m4v"],
        };
        assert_eq!(
            rename_warning("clip.png", mp4),
            Some("Saving as .png, but the contents are MP4.".to_string())
        );
        assert!(rename_warning("clip.mp4", mp4).is_none());
    }

    #[test]
    fn request_delete_opens_confirmation_when_enabled() {
        let mut app = viewing_app(&["photo.png"], 0);
        app.shared.config.standard.files.read_only = false;
        app.shared.config.standard.files.confirm_delete = true;
        let _ = update(&mut app.window, &mut app.shared, Message::RequestDelete);
        assert!(
            matches!(&app.window.modal, Some(Modal::ConfirmDelete(t)) if t.name() == "photo.png")
        );
    }

    #[test]
    fn submit_on_the_settings_modal_closes_it() {
        let mut app = empty_app();
        app.window.modal = Some(Modal::Settings);
        let _ = update(&mut app.window, &mut app.shared, Message::Submit);
        assert!(app.window.modal.is_none());
    }

    #[test]
    fn committing_the_same_name_closes_without_renaming() {
        let mut app = viewing_app(&["photo.png", "b.png"], 0);
        app.window.modal = Some(Modal::Rename {
            target: target("photo.png"),
            input: "photo.png".into(),
            format: None,
        });
        let _ = update(&mut app.window, &mut app.shared, Message::CommitRename);
        // The dialog closes, and an unchanged name is a no-op (no rename task).
        assert!(app.window.modal.is_none());
        assert_eq!(
            app.viewer().unwrap().nav.current().to_string_lossy(),
            "photo.png"
        );
    }

    #[test]
    fn committing_a_new_name_closes_the_dialog() {
        let mut app = viewing_app(&["photo.png", "b.png"], 0);
        app.window.modal = Some(Modal::Rename {
            target: target("photo.png"),
            input: "renamed.png".into(),
            format: None,
        });
        let _ = update(&mut app.window, &mut app.shared, Message::CommitRename);
        assert!(app.window.modal.is_none());
    }

    #[test]
    fn request_delete_without_confirmation_skips_the_modal() {
        let mut app = viewing_app(&["a.png"], 0);
        app.shared.config.standard.files.read_only = false;
        app.shared.config.standard.files.confirm_delete = false;
        let _ = update(&mut app.window, &mut app.shared, Message::RequestDelete);
        assert!(app.window.modal.is_none());
    }

    #[test]
    fn submit_on_confirm_delete_clears_the_modal() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.modal = Some(Modal::ConfirmDelete(target("a.png")));
        let _ = update(&mut app.window, &mut app.shared, Message::Submit);
        assert!(app.window.modal.is_none());
    }

    #[tokio::test]
    async fn delete_finished_error_raises_a_toast() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let before = app.window.toasts.len();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DeleteFinished("a.png".into(), Err("nope".into()), None),
        );
        assert!(app.window.toasts.len() > before);
    }

    #[tokio::test]
    async fn delete_finished_advances_to_the_survivor() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DeleteFinished("a.png".into(), Ok(()), None),
        );
        assert_eq!(
            app.viewer().unwrap().nav.current().to_string_lossy(),
            "b.png"
        );
    }

    #[tokio::test]
    async fn a_deleted_or_renamed_file_no_longer_counts_as_saved() {
        for message in [
            Message::DeleteFinished("a.png".into(), Ok(()), None),
            Message::RenameFinished("a.png".into(), "renamed.png".into(), Ok(()), None),
        ] {
            let mut app = viewing_app(&["a.png", "b.png"], 0);
            let prepared = &mut app.viewer_mut().unwrap().prepared_thumbs;
            prepared.extend(["a.png".into(), "b.png".into()]);
            let _ = update(&mut app.window, &mut app.shared, message);
            let prepared = &app.viewer().unwrap().prepared_thumbs;
            assert_eq!(prepared.iter().collect::<Vec<_>>(), [Path::new("b.png")]);
        }
    }

    #[tokio::test]
    async fn deleting_the_last_file_empties_the_session() {
        let mut app = viewing_app(&["only.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DeleteFinished("only.png".into(), Ok(()), None),
        );
        assert!(matches!(app.window.session, Session::Empty));
    }

    #[test]
    fn rename_finished_updates_the_navigation_entry() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameFinished("a.png".into(), "renamed.png".into(), Ok(()), None),
        );
        assert_eq!(
            app.viewer().unwrap().nav.current().to_string_lossy(),
            "renamed.png"
        );
    }

    #[test]
    fn the_dialogs_are_about_the_file_the_menu_was_opened_on() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        open_menu_on(&mut app, "b.png");
        let _ = update(&mut app.window, &mut app.shared, Message::RequestDelete);
        assert!(app.window.context_menu_pos.is_none());
        assert!(matches!(&app.window.modal, Some(Modal::ConfirmDelete(t)) if t.name() == "b.png"));

        app.window.modal = None;
        open_menu_on(&mut app, "b.png");
        let _ = update(&mut app.window, &mut app.shared, Message::RequestRename);
        assert!(matches!(&app.window.modal, Some(Modal::Rename { input, .. }) if input == "b.png"));
    }

    #[tokio::test]
    async fn read_only_mode_and_archives_refuse_a_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let entry = Target::thumbnail(archive_source(&dir, &["b.png"]), "b.png".into());
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.shared.config.standard.files.confirm_delete = false;
        for message in [Message::Delete(entry.clone()), Message::Rename(entry)] {
            let _ = update(&mut app.window, &mut app.shared, message);
        }
        app.shared.config.standard.files.read_only = true;
        for message in [
            Message::Delete(target("b.png")),
            Message::Rename(target("b.png")),
        ] {
            let _ = update(&mut app.window, &mut app.shared, message);
        }
        assert!(app.window.modal.is_none());
        assert_eq!(app.window.toasts.len(), 4, "each refusal says why");
    }

    #[tokio::test]
    async fn a_rename_acts_on_its_file_after_everything_else_changed() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let [a, b] = ["a.png", "b.png"].map(|name| write_png(&dir, name, 4, 4));
        let elsewhere = write_png(&other, "b.png", 4, 4);
        let mut app = viewing_app(&[a.to_str().unwrap(), b.to_str().unwrap()], 0);
        settle(&mut app, Message::Rename(target(b.to_str().unwrap()))).await;
        assert!(matches!(
            &app.window.modal,
            Some(Modal::Rename { format: Some(format), .. }) if format.label == "PNG"
        ));

        // The window moves to another folder while the dialog is open.
        app.window.session = viewing_app(&[elsewhere.to_str().unwrap()], 0)
            .window
            .session;
        settle(&mut app, Message::RenameInput("c.png".into())).await;
        settle(&mut app, Message::CommitRename).await;

        assert!(a.exists() && !b.exists() && dir.path().join("c.png").exists());
        assert!(elsewhere.exists());
        assert_eq!(app.viewer().unwrap().nav.current(), elsewhere);
    }

    /// Files that don't exist, so deleting them fails and moves nothing to the
    /// recycle bin.
    fn missing_files(dir: &tempfile::TempDir) -> [String; 3] {
        ["a.mp4", "b.mp4", "c.mp4"].map(|name| dir.path().join(name).to_string_lossy().into())
    }

    #[tokio::test]
    async fn a_delete_keeps_its_file_when_the_image_changes() {
        let dir = tempfile::tempdir().unwrap();
        let files = missing_files(&dir);
        let mut app = viewing_app(&files.each_ref().map(String::as_str), 0);
        let delete = Message::Delete(target(&files[1]));
        let _ = update(&mut app.window, &mut app.shared, delete);
        app.viewer_mut().unwrap().nav.set_cursor(2);
        let task = update(&mut app.window, &mut app.shared, Message::Submit);
        assert!(matches!(
            finish(task).await.as_slice(),
            [AppMessage::Modal(Message::DeleteFinished(path, Err(_), None))]
                if *path == Path::new(&files[1])
        ));
    }

    #[cfg(all(windows, feature = "video"))]
    #[tokio::test]
    async fn a_video_is_renamed_once_its_thumbnail_has_closed_it() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("a.mp4"), dir.path().join("b.mp4"));
        std::fs::write(&old, "video").unwrap();
        let reading = ThumbnailRead::start(&old);
        assert!(std::fs::rename(&old, &new).is_err());

        let mut app = viewing_app(&["other.png", old.to_str().unwrap()], 0);
        app.window.modal = Some(Modal::Rename {
            target: target(old.to_str().unwrap()),
            input: "b.mp4".into(),
            format: None,
        });
        settle(&mut app, Message::CommitRename).await;
        assert!(reading.was_stopped());
        assert!(new.exists() && !old.exists());
        assert_eq!(app.viewer().unwrap().nav.files()[1], new);
        assert!(app.window.toasts.is_empty());
    }

    #[cfg(all(windows, feature = "video"))]
    #[tokio::test]
    async fn a_delete_stops_the_thumbnail_reading_the_video() {
        let dir = tempfile::tempdir().unwrap();
        let [file, ..] = missing_files(&dir);
        let reading = ThumbnailRead::start(Path::new(&file));
        let mut app = viewing_app(&["other.png", &file], 0);
        app.window.modal = Some(Modal::ConfirmDelete(target(&file)));
        let task = update(&mut app.window, &mut app.shared, Message::Submit);
        assert_eq!(finish(task).await.len(), 1);
        assert!(reading.was_stopped());
    }

    #[tokio::test]
    async fn deleting_another_file_leaves_the_view_alone() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 1);
        let viewer = app.viewer_mut().unwrap();
        viewer.rotation = 1;
        viewer.zoom = 3.0;
        for path in ["a.png", "c.png", "not-listed.png"] {
            let done = Message::DeleteFinished(path.into(), Ok(()), None);
            let _ = update(&mut app.window, &mut app.shared, done);
        }
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.files(), [PathBuf::from("b.png")]);
        assert_eq!((viewer.rotation, viewer.zoom), (1, 3.0));
        assert_eq!(app.window.toasts.len(), 3);
    }

    #[tokio::test]
    async fn renaming_another_file_leaves_the_view_alone() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut().unwrap().rotation = 1;
        // Crossing the image and video line reloads only the file in view.
        let done = Message::RenameFinished("b.png".into(), "b.mp4".into(), Ok(()), None);
        let _ = update(&mut app.window, &mut app.shared, done);
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.files()[1], Path::new("b.mp4"));
        assert_eq!(viewer.rotation, 1);
    }

    #[tokio::test]
    async fn a_neighbor_renamed_while_loading_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("b.png");
        let new = write_png(&dir, "c.png", 6, 4);
        let mut app = viewing_app(&["a.png", old.to_str().unwrap()], 0);
        let key = ImageKey::new(&Source::Fs, &old);
        let store = &mut app.shared.store;
        let (lease, _) = store.request(key, old.clone(), Source::Fs, Tier::View);
        app.viewer_mut().unwrap().cache.insert(old.clone(), lease);

        let done = Message::RenameFinished(old, new.clone(), Ok(()), None);
        let task = update(&mut app.window, &mut app.shared, done);
        let loaded = finish(task).await.into_iter().any(|message| {
            matches!(message, AppMessage::Media(MediaMessage::Decoded { path, .. }) if path == new)
        });
        assert!(loaded);
    }

    #[tokio::test]
    async fn deleting_another_file_loads_the_thumbnails_that_move_up() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        let done = Message::DeleteFinished("b.png".into(), Ok(()), None);
        let _ = update(&mut app.window, &mut app.shared, done);
        let loading = &app.viewer().unwrap().in_flight_thumbs;
        assert!(loading.contains(Path::new("c.png")));
    }

    #[tokio::test]
    async fn deleting_the_image_being_opened_stops_the_spinner() {
        for (displayed, still_loading) in [
            (
                DisplayedImage::Full {
                    original_size: (2, 2),
                },
                false,
            ),
            (DisplayedImage::None, true),
        ] {
            let mut app = viewing_app(&["a.png", "b.png"], 0);
            app.viewer_mut().unwrap().displayed = displayed;
            let _ = navigate(&mut app.window, &mut app.shared, NavTarget::Index(1));
            assert_eq!(app.viewer().unwrap().pending_nav, Some(1));

            let done = Message::DeleteFinished("b.png".into(), Ok(()), None);
            let _ = update(&mut app.window, &mut app.shared, done);
            let viewer = app.viewer().unwrap();
            assert_eq!(viewer.pending_nav, None);
            assert_eq!(viewer.pending_since.is_some(), still_loading);
        }
    }

    #[test]
    fn returning_to_the_current_image_stops_the_spinner() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut().unwrap().displayed = DisplayedImage::Full {
            original_size: (2, 2),
        };
        for index in [1, 0] {
            let _ = navigate(&mut app.window, &mut app.shared, NavTarget::Index(index));
        }
        let viewer = app.viewer().unwrap();
        assert!(viewer.pending_nav.is_none() && viewer.pending_since.is_none());
    }

    #[test]
    fn a_format_sniffed_for_another_file_is_dropped() {
        let mut app = viewing_app(&["a.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Rename(target("a.png")),
        );
        let png = crate::media::sniff_format(b"\x89PNG\r\n\x1a\n");
        assert!(png.is_some());
        for (path, known) in [("b.png", false), ("a.png", true)] {
            let sniffed = Message::FormatSniffed(path.into(), png);
            let _ = update(&mut app.window, &mut app.shared, sniffed);
            assert!(
                matches!(&app.window.modal, Some(Modal::Rename { format, .. }) if format.is_some() == known)
            );
        }
    }

    #[test]
    fn taking_the_open_video_releases_its_session() {
        let mut app = viewing_app(&["clip.mp4"], 0);
        let path = app.viewer().unwrap().nav.current().to_path_buf();
        let open = || {
            crate::video::VideoSession::open(path.clone(), Duration::ZERO, 0.4, false, true, false)
        };
        app.viewer_mut().unwrap().video.session = Some(open());
        // A file op on the open video releases its session so the file unlocks.
        assert!(take_open_video(&mut app.window, &path).is_some());
        assert!(app.viewer().unwrap().video.session.is_none());
        // A different file leaves the video alone.
        app.viewer_mut().unwrap().video.session = Some(open());
        assert!(take_open_video(&mut app.window, Path::new("other.mp4")).is_none());
        assert!(app.viewer().unwrap().video.session.is_some());
    }

    /// Open a session on the viewer's current file and take its resume memo,
    /// as a delete or rename of the open video does.
    fn open_and_take(
        app: &mut crate::app::test_support::TestApp,
        path: &Path,
    ) -> Option<VideoResume> {
        app.viewer_mut().unwrap().video.session = Some(crate::video::VideoSession::open(
            path.to_path_buf(),
            Duration::ZERO,
            0.4,
            false,
            true,
            false,
        ));
        take_open_video(&mut app.window, path)
    }

    #[tokio::test]
    async fn a_failed_video_delete_restores_the_session() {
        let mut app = viewing_app(&["clip.mp4"], 0);
        let path = app.viewer().unwrap().nav.current().to_path_buf();
        let resume = open_and_take(&mut app, &path);
        assert!(resume.is_some());
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DeleteFinished(path.clone(), Err("locked".into()), resume),
        );
        let viewer = app.viewer().unwrap();
        let session = viewer.video.session.as_ref().expect("session restored");
        // The memo carries the session's own settings through suspend/resume.
        assert_eq!(session.path, path);
        assert_eq!(session.volume, 0.4);
        assert!(!session.muted);
        assert!(session.looping());
    }

    #[tokio::test]
    async fn a_failed_delete_after_navigation_leaves_the_video_closed() {
        let mut app = viewing_app(&["clip.mp4", "b.png"], 0);
        let path = app.viewer().unwrap().nav.current().to_path_buf();
        let resume = open_and_take(&mut app, &path);
        // The user moved on while the delete was retrying.
        app.viewer_mut().unwrap().nav.set_cursor(1);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DeleteFinished(path, Err("locked".into()), resume),
        );
        // Resuming now would paint the old video over the new file.
        assert!(app.viewer().unwrap().video.session.is_none());
    }

    #[tokio::test]
    async fn a_failed_rename_after_navigation_leaves_the_video_closed() {
        let mut app = viewing_app(&["clip.mp4", "b.png"], 0);
        let old = app.viewer().unwrap().nav.current().to_path_buf();
        let resume = open_and_take(&mut app, &old);
        app.viewer_mut().unwrap().nav.set_cursor(1);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameFinished(old, "clip2.mp4".into(), Err("locked".into()), resume),
        );
        assert!(app.viewer().unwrap().video.session.is_none());
    }

    #[cfg(feature = "video")]
    #[tokio::test]
    async fn a_renamed_video_resumes_at_its_new_path() {
        let mut app = viewing_app(&["clip.mp4", "b.png"], 0);
        let old = app.viewer().unwrap().nav.current().to_path_buf();
        let resume = open_and_take(&mut app, &old);
        let new = PathBuf::from("clip2.mp4");
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameFinished(old, new.clone(), Ok(()), resume),
        );
        let viewer = app.viewer().unwrap();
        let session = viewer.video.session.as_ref().expect("session resumed");
        assert_eq!(session.path, new);
        assert_eq!(session.volume, 0.4);
        assert!(session.looping());
    }

    #[cfg(feature = "video")]
    #[tokio::test]
    async fn a_renamed_video_does_not_resume_after_navigation() {
        let mut app = viewing_app(&["clip.mp4", "b.png"], 0);
        let old = app.viewer().unwrap().nav.current().to_path_buf();
        let resume = open_and_take(&mut app, &old);
        app.viewer_mut().unwrap().nav.set_cursor(1);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameFinished(old, "clip2.mp4".into(), Ok(()), resume),
        );
        assert!(app.viewer().unwrap().video.session.is_none());
    }

    #[tokio::test]
    async fn rename_finished_error_raises_a_toast() {
        let mut app = viewing_app(&["a.png"], 0);
        let before = app.window.toasts.len();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::RenameFinished("a.png".into(), "b.png".into(), Err("nope".into()), None),
        );
        assert!(app.window.toasts.len() > before);
    }

    #[test]
    fn rename_refresh_tracks_the_image_video_boundary() {
        // The open video keeps a video name: resume in place at its position.
        assert_eq!(rename_refresh(true, true, true), RenameRefresh::Resume);
        // Crossing the line either way reloads so controls appear or vanish.
        assert_eq!(rename_refresh(false, true, false), RenameRefresh::Reload);
        assert_eq!(rename_refresh(true, false, true), RenameRefresh::Reload);
        // Staying on the same side leaves the current display untouched.
        assert_eq!(rename_refresh(false, false, false), RenameRefresh::Keep);
        assert_eq!(rename_refresh(true, true, false), RenameRefresh::Keep);
    }

    #[test]
    fn stem_selection_stops_before_the_extension() {
        assert_eq!(name_stem_len("photo.png"), Some(5));
        assert_eq!(name_stem_len("my.photo.png"), Some(8));
        assert_eq!(name_stem_len("IMG.JPG"), Some(3));
        // Nothing to protect: no extension, or a leading-dot name.
        assert_eq!(name_stem_len("noext"), None);
        assert_eq!(name_stem_len(".png"), None);
    }

    #[test]
    fn warns_only_when_the_extension_misrepresents_the_file() {
        let png = crate::media::FileFormat {
            label: "PNG",
            extensions: &["png"],
        };
        assert!(rename_warning("photo.jpg", png).unwrap().contains("PNG"));
        assert!(rename_warning("photo.png", png).is_none());
        // Case-insensitive, and a missing extension says nothing.
        assert!(rename_warning("photo.PNG", png).is_none());
        assert!(rename_warning("photo", png).is_none());
        // Every honest extension for the format is accepted.
        let jpeg = crate::media::FileFormat {
            label: "JPEG",
            extensions: &["jpg", "jpeg"],
        };
        assert!(rename_warning("photo.jpeg", jpeg).is_none());
    }
}
