//! Copying an image to the clipboard as a bitmap.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use iced::Task;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::app::state::{DisplayedImage, Viewer};
use crate::app::target::{Origin, Target};
use crate::app::{ContextMenuMessage, Message, Shared, Window};
use crate::components::toasts::ToastKind;
use crate::i18n::fl;
use crate::media::animation::first_frame_rgba;
use crate::media::store::ImageKey;

use super::media_tasks::load_pixels;
use super::{copy_bitmap, copy_rgba_bitmap, push_toast};

type Copied = Result<(), String>;

/// Numbers every copy to the clipboard and lets one write at a time, so a slow
/// one can't replace a copy made after it.
#[derive(Debug, Default)]
pub(crate) struct CopyOrder {
    latest: Arc<AtomicU64>,
    writing: Arc<Mutex<()>>,
}

#[derive(Clone)]
pub(crate) struct Claim {
    latest: Arc<AtomicU64>,
    writing: Arc<Mutex<()>>,
    number: u64,
}

impl CopyOrder {
    pub(crate) fn claim(&self) -> Claim {
        Claim {
            latest: self.latest.clone(),
            writing: self.writing.clone(),
            number: self.latest.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }
}

impl Claim {
    /// The right to write until dropped, once the copy being written is done.
    /// `None` if a newer copy has been made by then.
    async fn turn(self) -> Option<OwnedMutexGuard<()>> {
        let turn = self.writing.lock_owned().await;
        (self.latest.load(Ordering::Relaxed) == self.number).then_some(turn)
    }
}

/// Copy the image being viewed as it looks on screen, or any other file as it
/// is on disk.
pub(crate) fn copy_image(win: &mut Window, shared: &mut Shared, target: Target) -> Task<Message> {
    let viewed = win.viewer().filter(|viewer| {
        target.origin == Origin::Viewer
            && ImageKey::new(&viewer.source, viewer.nav.current())
                == ImageKey::new(&target.source, &target.path)
    });
    let copy = match viewed {
        Some(viewer) => match copy_viewed(viewer, shared) {
            Some(copy) => write(shared.copies.claim(), copy),
            None => return push_toast(win, shared, ToastKind::Info, fl!("still-loading")),
        },
        None => copy_file(shared, target),
    };
    copy.map(|result| Message::ContextMenu(ContextMenuMessage::CopyImageFinished(result)))
}

/// The displayed pixels, turned as the view is. `None` while they load.
fn copy_viewed(
    viewer: &Viewer,
    shared: &Shared,
) -> Option<Box<dyn FnOnce() -> Copied + Send + 'static>> {
    let turns = viewer.rotation;
    match &viewer.displayed {
        // The still owns no pixels. Copy the store's full-res source.
        DisplayedImage::Full { .. } => {
            let key = ImageKey::new(&viewer.source, viewer.nav.current());
            let ram = shared.store.ram(&key)?;
            Some(Box::new(move || copy_bitmap(&ram.handle, turns)))
        }
        DisplayedImage::Animated { .. } => {
            let handle = viewer.anim_player.current_handle()?;
            Some(Box::new(move || copy_bitmap(&handle, turns)))
        }
        DisplayedImage::Video { .. } => {
            let frame = viewer.video.frame.clone()?;
            Some(Box::new(move || {
                let (w, h, rgba) = frame.to_rgba();
                copy_rgba_bitmap(w, h, rgba.into(), frame.rotation + turns)
            }))
        }
        DisplayedImage::None | DisplayedImage::Placeholder(_) | DisplayedImage::Error(_) => None,
    }
}

/// Copy a file from memory if some window has it loaded, otherwise from disk.
fn copy_file(shared: &Shared, target: Target) -> Task<Copied> {
    let claim = shared.copies.claim();
    let key = ImageKey::new(&target.source, &target.path);
    if let Some(ram) = shared.store.ram(&key) {
        return write(claim, move || copy_bitmap(&ram.handle, 0));
    }
    if let Some(ram) = shared.anim_store.ram(&key) {
        return write(claim, move || {
            let (width, height) = (ram.frames.width, ram.frames.height);
            copy_rgba_bitmap(width, height, first_frame_rgba(&ram.frames).into(), 0)
        });
    }
    let load = load_pixels(shared.pipeline.clone(), target.source, target.path);
    Task::future(load).then(move |result| {
        write(claim.clone(), move || {
            let pixels = result.map_err(|e| e.to_string())?;
            copy_rgba_bitmap(pixels.width, pixels.height, pixels.rgba.into(), 0)
        })
    })
}

/// Run `copy` on a worker, unless a newer copy has been made by then.
pub(crate) fn write(claim: Claim, copy: impl FnOnce() -> Copied + Send + 'static) -> Task<Copied> {
    Task::future(async move {
        let turn = claim.turn().await?;
        let copied = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            copy()
        });
        Some(copied.await.unwrap_or_else(|e| Err(e.to_string())))
    })
    .and_then(Task::done)
}

/// Put `text` on the clipboard, in order with the other copies.
pub(crate) fn write_text(claim: Claim, text: String) -> Task<Message> {
    Task::future(claim.turn()).and_then(move |turn| {
        let done = Task::future(async move { drop(turn) }).discard();
        iced::clipboard::write(text.clone()).chain(done)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use iced::futures::{FutureExt, StreamExt};

    use super::*;
    use crate::app::test_support::{cache_image, clipboard_texts, finish, viewing_app};
    use crate::media::pipeline::Source;

    #[tokio::test]
    async fn a_copy_overtaken_by_a_newer_one_never_writes() {
        let order = CopyOrder::default();
        let (slow, newer) = (order.claim(), order.claim());
        let wrote = Arc::new(AtomicBool::new(false));
        let flag = wrote.clone();
        let slow = write(slow, move || {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert!(finish(slow).await.is_empty());
        assert!(!wrote.load(Ordering::Relaxed));
        assert_eq!(finish(write(newer, || Ok(()))).await, [Ok(())]);
    }

    #[test]
    fn a_newer_copy_waits_for_the_one_being_written() {
        let order = CopyOrder::default();
        let writing = order.claim().turn().now_or_never().unwrap();
        assert!(writing.is_some());
        let mut newer = Box::pin(order.claim().turn());
        assert!((&mut newer).now_or_never().is_none());
        drop(writing);
        assert!(newer.now_or_never().unwrap().is_some());
    }

    #[tokio::test]
    async fn a_copy_keeps_others_out_until_it_is_written() {
        let order = CopyOrder::default();
        let writing = order.writing.clone();
        let copy = write(order.claim(), move || {
            assert!(writing.try_lock().is_err());
            Ok(())
        });
        assert_eq!(finish(copy).await, [Ok(())]);
        assert!(order.writing.try_lock().is_ok());
    }

    #[tokio::test]
    async fn copied_text_takes_its_turn_like_an_image() {
        let order = CopyOrder::default();
        let (overtaken, latest) = (order.claim(), order.claim());
        let old = clipboard_texts(write_text(overtaken, "old".into()));
        assert!(old.collect::<Vec<_>>().await.is_empty());
        let new = clipboard_texts(write_text(latest, "new".into()));
        assert_eq!(new.collect::<Vec<_>>().await, ["new"]);
        assert!(order.writing.try_lock().is_ok());
    }

    // push_toast schedules a tokio timer, so this needs a runtime in scope.
    #[tokio::test]
    async fn the_viewed_image_has_to_be_loaded_but_a_thumbnail_does_not() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let viewed = app.window.current_target().unwrap();
        let _ = copy_image(&mut app.window, &mut app.shared, viewed);
        assert_eq!(app.window.toasts.len(), 1);

        // There is no such file, so reading it fails and copies nothing.
        let thumbnail = Target::thumbnail(Source::Fs, "a.png".into());
        let results = finish(copy_image(&mut app.window, &mut app.shared, thumbnail)).await;
        assert!(matches!(
            results.as_slice(),
            [Message::ContextMenu(ContextMenuMessage::CopyImageFinished(
                Err(_)
            ))]
        ));
        assert_eq!(app.window.toasts.len(), 1);
    }

    #[tokio::test]
    async fn the_viewed_image_is_copied_from_memory() {
        let mut app = viewing_app(&["a.png"], 0);
        cache_image(&mut app, "a.png");
        app.viewer_mut().unwrap().displayed = DisplayedImage::Full {
            original_size: (2, 2),
        };
        assert!(copy_viewed(app.viewer().unwrap(), &app.shared).is_some());
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_reports_why() {
        let app = viewing_app(&["a.png"], 0);
        let missing = Target::thumbnail(Source::Fs, "nowhere/b.png".into());
        let results = finish(copy_file(&app.shared, missing)).await;
        assert!(matches!(results.as_slice(), [Err(_)]), "{results:?}");
    }
}
