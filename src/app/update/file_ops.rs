use std::path::{Path, PathBuf};

use iced::Task;
use iced::widget::image::Handle;

use crate::components::modal::VideoResume;
use crate::components::toasts::ToastKind;
use crate::i18n::fl;
use crate::media::pipeline::Pipeline;

use super::push_toast;
use crate::app::target::Target;
use crate::app::{Message, ModalMessage, Shared, Window};

/// Whether `target` may be renamed or deleted: requires a filesystem source and
/// read-only mode off. Refusals return the toast task explaining why.
pub(crate) fn allow_file_op(
    win: &mut Window,
    shared: &mut Shared,
    target: &Target,
) -> Result<(), Task<Message>> {
    let reason = if !target.is_fs() {
        fl!("archive-read-only")
    } else if shared.config.standard.files.read_only {
        fl!("read-only-on")
    } else {
        return Ok(());
    };
    Err(push_toast(win, shared, ToastKind::Info, reason))
}

/// Move a file to the recycle bin, off-thread. `resume` restores a video that
/// was torn down to free its handle, should the delete fail.
pub(crate) fn fire_delete(
    win: &mut Window,
    _shared: &mut Shared,
    path: PathBuf,
    resume: Option<VideoResume>,
) -> Task<Message> {
    win.modal = None;
    let target = path.clone();
    Task::perform(
        change_file(target, |path| trash::delete(path)),
        move |result| Message::Modal(ModalMessage::DeleteFinished(path, result, resume)),
    )
}

/// Delete or rename a file off-thread, once FFmpeg has closed it. Windows
/// refuses both while a video is open, and it stays open for a moment after its
/// session drops or its thumbnail is stopped.
pub(crate) async fn change_file<E: ToString + Send + 'static>(
    path: PathBuf,
    change: impl FnOnce(&Path) -> Result<(), E> + Send + 'static,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let _closed = crate::video::close(&path);
        change(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Rename a file, but not over one that already has the name. Checked here
/// since one can appear while [`change_file`] waits.
pub(crate) fn rename_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(fl!("error-name-taken"));
    }
    std::fs::rename(from, to).map_err(|e| e.to_string())
}

/// Put the displayed image on the clipboard as bitmap data, turned by `turns`
/// quarter turns clockwise.
pub(crate) fn copy_bitmap(handle: &Handle, turns: u8) -> Result<(), String> {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = handle
    else {
        return Err(fl!("error-no-pixels"));
    };
    if !turns.is_multiple_of(4) {
        return copy_rgba_bitmap(*width, *height, pixels.as_ref().into(), turns);
    }
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard
        .set_image(arboard::ImageData {
            width: *width as usize,
            height: *height as usize,
            bytes: std::borrow::Cow::Borrowed(pixels),
        })
        .map_err(|e| e.to_string())
}

/// Put raw RGBA pixels on the clipboard as bitmap data. Used for video,
/// whose current frame is converted from YUV on demand, and for turned stills.
pub(crate) fn copy_rgba_bitmap(
    width: u32,
    height: u32,
    pixels: std::borrow::Cow<'_, [u8]>,
    turns: u8,
) -> Result<(), String> {
    let (width, height, pixels) = crate::media::turn_rgba(width, height, pixels, turns)
        .ok_or_else(|| fl!("error-pixel-size"))?;
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard
        .set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Owned(pixels),
        })
        .map_err(|e| e.to_string())
}

/// Drop a deleted/renamed file's entry from the persistent thumbnail
/// store so the thumbnail can't outlive the file.
pub(crate) fn purge_disk_thumb(pipeline: &Pipeline, path: &std::path::Path) -> Task<Message> {
    let Some(disk) = pipeline.disk() else {
        return Task::none();
    };
    let container = path
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .to_path_buf();
    let name = path.file_name().unwrap_or_default().to_owned();
    Task::future(async move {
        let _ = tokio::task::spawn_blocking(move || disk.remove(&container, &name)).await;
    })
    .discard()
}

/// Validate a rename input: non-empty, no path/invalid characters, and a
/// supported image extension (anything else would vanish from the list).
pub(crate) fn validate_rename(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty() {
        return Err(fl!("error-name-empty"));
    }
    if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) {
        return Err(fl!("error-name-invalid"));
    }
    let supported = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(crate::config::AppConfig::is_supported_extension);
    if !supported {
        return Err(fl!("error-name-extension"));
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::validate_rename;

    #[cfg(all(windows, feature = "video"))]
    #[tokio::test]
    async fn a_change_waits_until_the_video_is_closed() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("a.mp4"), dir.path().join("b.mp4"));
        std::fs::write(&old, "video").unwrap();
        // FFmpeg shares reading and writing, but not deleting.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&old)
            .unwrap();
        let open = crate::video::OpenFile::playback(&old, Arc::new(AtomicBool::new(true)));
        assert!(std::fs::rename(&old, &new).is_err());

        let (started, early) = std::sync::mpsc::channel();
        let to = new.clone();
        let rename = tokio::spawn(super::change_file(old, move |old| {
            let _ = started.send(());
            std::fs::rename(old, to)
        }));
        tokio::task::yield_now().await;
        let quiet = std::time::Duration::from_millis(100);
        assert!(early.recv_timeout(quiet).is_err(), "it is still open");
        drop(file);
        drop(open);
        assert_eq!(rename.await.unwrap(), Ok(()));
        assert!(new.exists());
    }

    #[cfg(all(windows, feature = "video"))]
    #[tokio::test]
    async fn a_video_is_deleted_once_its_thumbnail_has_closed_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, "video").unwrap();
        let reading = crate::app::test_support::ThumbnailRead::start(&path);
        assert!(std::fs::remove_file(&path).is_err());
        // Not the recycle bin, which would keep the file.
        let deleted = super::change_file(path.clone(), |path| std::fs::remove_file(path)).await;
        assert!(reading.was_stopped());
        assert_eq!(deleted, Ok(()));
        assert!(!path.exists());
    }

    #[test]
    fn renaming_keeps_a_file_that_already_has_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("a.png"), dir.path().join("b.png"));
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        assert!(super::rename_file(&old, &new).is_err());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "new");

        std::fs::remove_file(&new).unwrap();
        assert_eq!(super::rename_file(&old, &new), Ok(()));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "old");
    }

    #[test]
    fn validate_rename_rejects_bad_input() {
        assert!(validate_rename("").is_err());
        assert!(validate_rename("   ").is_err());
        assert!(validate_rename("a/b.png").is_err());
        assert!(validate_rename("a?.png").is_err());
        assert!(validate_rename("noextension").is_err());
        assert!(validate_rename("file.txt").is_err());
    }

    #[test]
    fn validate_rename_accepts_supported_names() {
        assert_eq!(validate_rename(" photo.png ").unwrap(), "photo.png");
        assert_eq!(validate_rename("IMG_1234.JPG").unwrap(), "IMG_1234.JPG");
    }
}
