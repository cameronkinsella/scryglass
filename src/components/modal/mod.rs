use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum Message {
    RequestDelete,
    ConfirmDeleteNow,
    DeleteFinished(PathBuf, Result<(), String>, Option<VideoResume>),
    RequestRename,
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
use crate::app::update::{
    change_file, complete_navigation, file_op_target, fire_delete, purge_disk_thumb, push_toast,
    rename_file, validate_rename,
};
use crate::app::{Message as AppMessage, Modal, Shared, Window};
use crate::components::empty;
use crate::components::toasts::ToastKind;
use crate::i18n::fl;

pub(crate) fn view<'a>(win: &'a Window, _shared: &'a Shared) -> Element<'a, AppMessage> {
    match &win.modal {
        Some(Modal::ConfirmDelete(path)) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            widget::confirm_delete(&name).map(AppMessage::Modal)
        }
        Some(Modal::Rename { input, format }) => {
            let warning = format.and_then(|f| rename_warning(input, f));
            widget::rename_dialog(win.id, input, warning.as_deref()).map(AppMessage::Modal)
        }
        _ => empty(),
    }
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::RequestDelete => {
            let target = match file_op_target(win, shared) {
                Ok(target) => target,
                Err(refusal) => return refusal,
            };
            if shared.config.standard.files.confirm_delete {
                win.modal = Some(Modal::ConfirmDelete(target));
                Task::none()
            } else {
                let resume = take_open_video(win, &target);
                fire_delete(win, shared, target, resume)
            }
        }

        Message::ConfirmDeleteNow => {
            let Some(Modal::ConfirmDelete(path)) = win.modal.take() else {
                return Task::none();
            };
            let resume = take_open_video(win, &path);
            fire_delete(win, shared, path, resume)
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
                let purge = purge_disk_thumb(&shared.pipeline, &path);
                let Some(viewer) = win.viewer_mut() else {
                    return purge;
                };
                viewer.cache.remove(&path);
                shared
                    .thumbs
                    .remove(&crate::media::pipeline::thumb_key(&viewer.source, &path));
                viewer.anim_player.remove(&path);
                viewer.failed_thumbs.remove(&path);
                viewer.prepared_thumbs.remove(&path);
                viewer.failed_loads.remove(&path);

                if !viewer.nav.remove(&path) {
                    win.session = Session::Empty;
                    let toast = push_toast(win, shared, ToastKind::Info, fl!("moved-to-bin"));
                    return Task::batch([purge, toast]);
                }
                let cursor = viewer.nav.cursor();
                let nav = complete_navigation(win, shared, cursor, true);
                let toast = push_toast(win, shared, ToastKind::Info, fl!("moved-to-bin"));
                Task::batch([purge, nav, toast])
            }
        },

        Message::RequestRename => {
            let target = match file_op_target(win, shared) {
                Ok(target) => target,
                Err(refusal) => return refusal,
            };
            let input = target
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let format = sniff_file_format(&target);
            // Preselect the name but not the extension, so a quick retype keeps
            // the extension. Whole-field select when there's nothing to protect.
            let id = widget::rename_input_id(win.id);
            let select = match name_stem_len(&input) {
                Some(len) => iced::widget::operation::select_range(id.clone(), 0, len),
                None => iced::widget::operation::select_all(id.clone()),
            };
            win.modal = Some(Modal::Rename { input, format });
            Task::batch([iced::widget::operation::focus(id), select])
        }

        Message::RenameInput(text) => {
            if let Some(Modal::Rename { input, .. }) = &mut win.modal {
                *input = text;
            }
            Task::none()
        }

        Message::CommitRename => {
            let Some(Modal::Rename { input, .. }) = &win.modal else {
                return Task::none();
            };
            let name = match validate_rename(input) {
                Ok(name) => name,
                Err(e) => return push_toast(win, shared, ToastKind::Error, e),
            };
            let Some(viewer) = win.viewer() else {
                return Task::none();
            };
            let old = viewer.nav.current().to_path_buf();
            let new = old.parent().unwrap_or(Path::new("")).join(name);
            win.modal = None;
            if new == old {
                return Task::none();
            }
            if new.exists() {
                return push_toast(win, shared, ToastKind::Error, fl!("error-name-taken"));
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
                let purge = purge_disk_thumb(&shared.pipeline, &old);
                if let Some(viewer) = win.viewer_mut() {
                    viewer.nav.rename(&old, new.clone());
                    // Carry the store lease to the new path so the on-screen image
                    // stays resident across the rename (it still points at the same
                    // pixels until a fresh decode under the new name). The entry
                    // rekeys with it, or a later evict and restore would re-decode
                    // the old, vanished path and wedge on the blur.
                    if let Some(mut lease) = viewer.cache.remove(&old) {
                        let new_key = crate::media::store::ImageKey::new(&viewer.source, &new);
                        shared.store.rename(&mut lease, new_key, new.clone());
                        viewer.cache.insert(new.clone(), lease);
                    }
                    let old_thumb = crate::media::pipeline::thumb_key(&viewer.source, &old);
                    let new_thumb = crate::media::pipeline::thumb_key(&viewer.source, &new);
                    if let Some(thumb) = shared.thumbs.remove(&old_thumb) {
                        let cost = thumb.byte_cost();
                        shared.thumbs.insert(new_thumb, thumb, cost);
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
                        purge
                    }
                    // The rename crossed the image/video line, so reload the
                    // current file to show or hide the player and its controls.
                    RenameRefresh::Reload => match win.viewer().map(|v| v.nav.cursor()) {
                        Some(cursor) => {
                            Task::batch([purge, complete_navigation(win, shared, cursor, true)])
                        }
                        None => purge,
                    },
                    RenameRefresh::Keep => purge,
                }
            }
        },

        Message::Submit => match &win.modal {
            Some(Modal::ConfirmDelete(_)) => update(win, shared, Message::ConfirmDeleteNow),
            Some(Modal::Rename { .. }) => update(win, shared, Message::CommitRename),
            Some(Modal::Settings) => update(win, shared, Message::Cancel),
            None => Task::none(),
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
fn sniff_file_format(path: &Path) -> Option<crate::media::FileFormat> {
    use std::io::Read;
    let mut magic = [0u8; 16];
    let mut file = std::fs::File::open(path).ok()?;
    let read = file.read(&mut magic).ok()?;
    let magic = &magic[..read];
    crate::media::sniff_format(magic).or_else(|| crate::media::sniff_video(magic))
}

/// A note for the rename dialog when the typed extension would mislabel the
/// file (naming a PNG ".jpg", say). `None` when the extension fits or is absent.
fn rename_warning(name: &str, format: crate::media::FileFormat) -> Option<String> {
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
    use crate::app::test_support::{empty_app, viewing_app};

    #[test]
    fn rename_input_updates_the_dialog_text() {
        let mut app = empty_app();
        app.window.modal = Some(Modal::Rename {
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
            matches!(&app.window.modal, Some(Modal::ConfirmDelete(p)) if p.ends_with("photo.png"))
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
        app.window.modal = Some(Modal::ConfirmDelete("a.png".into()));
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
