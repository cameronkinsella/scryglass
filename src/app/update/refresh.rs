//! Files another program changed while their folder is open. The old version
//! stays on screen until the new one is ready, and a file that cannot be read
//! yet is left alone until the folder goes quiet.

use std::collections::HashSet;
use std::path::PathBuf;

use iced::Task;

use super::media_tasks::{load_exif, probe_size};
use super::{complete_navigation, purge_disk_thumbs, refresh_thumbs, run_jobs};
use crate::app::folder_watch::Changes;
use crate::app::state::DisplayedImage;
use crate::app::{Message, Shared, Window};
use crate::media::pipeline::{Lane, thumb_key};
use crate::media::store::{ImageKey, Job, Tier};

/// The files `changes` names, and all this window has loaded if some of the
/// events were lost.
pub(super) fn affected(win: &Window, shared: &Shared, changes: Changes) -> HashSet<PathBuf> {
    let mut paths = changes.files;
    if let Some(viewer) = win.viewer().filter(|_| changes.lost) {
        paths.extend(viewer.cache.keys().cloned());
        paths.extend(viewer.anim_player.leased_paths().cloned());
        paths.insert(viewer.nav.current().to_path_buf());
        paths.extend(crate::components::gallery::held(viewer, shared));
    }
    paths
}

/// Decode the changed images this window has loaded again. A video keeps
/// playing the version it opened.
pub(super) fn files_changed(
    win: &mut Window,
    shared: &mut Shared,
    paths: impl IntoIterator<Item = PathBuf>,
) -> Task<Message> {
    let (window, view) = (win.id, win.viewport_size);
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let mut tasks = Vec::new();
    for path in paths {
        let key = ImageKey::new(&viewer.source, &path);
        let thumb = thumb_key(&viewer.source, &path);
        crate::components::gallery::mark_outdated(viewer, shared, &path);
        shared.thumbs.mark_outdated(thumb);
        let is_current = viewer.nav.current() == path;
        let leased = viewer
            .cache
            .get(&path)
            .is_some_and(|lease| shared.store.tracks(lease));
        let outcome = if leased {
            shared.store.refresh(&key)
        } else if !viewer.anim_player.has_cached(&path) {
            continue;
        } else if is_current {
            // Only decoding tells whether it is still an animation, and the
            // still store runs those decodes.
            let source = viewer.source.clone();
            let (lease, outcome) =
                shared
                    .store
                    .request(key.clone(), path.clone(), source, Tier::Full);
            // Another window may have it loaded as a still already.
            let loaded = outcome.jobs.is_empty() && lease.texture().is_some();
            viewer.cache.insert(path.clone(), lease);
            if loaded {
                shared.store.refresh(&key)
            } else {
                outcome
            }
        } else {
            // Navigating to it decodes it afresh.
            viewer.anim_player.remove(&path);
            continue;
        };
        let lane = if is_current {
            Lane::Current
        } else {
            Lane::Prefetch
        };
        let decodes = |job: &Job| matches!(job, Job::Decode { .. });
        if outcome.jobs.iter().any(decodes) {
            viewer.in_flight.insert(path);
        }
        let pipeline = &shared.pipeline;
        tasks.push(run_jobs(window, outcome.jobs, pipeline, lane, view));
    }
    Task::batch(tasks)
}

/// Catch up on what can wait until the writer is done: thumbnails, the file
/// size and info on screen, the galleries, and files that would not open before.
/// `lost` says that others may have changed too.
pub(super) fn files_settled(
    win: &mut Window,
    shared: &mut Shared,
    paths: &HashSet<PathBuf>,
    lost: bool,
) -> Task<Message> {
    let Some(viewer) = win.viewer().filter(|viewer| viewer.is_fs()) else {
        return Task::none();
    };
    // The writer may have let go of the file without another change to report.
    let failed = |path: &&PathBuf| {
        let lease = viewer.cache.get(*path);
        lease.is_some_and(|lease| shared.store.load_failed(lease))
    };
    let failed: Vec<PathBuf> = paths.iter().filter(failed).cloned().collect();
    for path in paths.iter().filter(|path| viewer.cache.contains_key(*path)) {
        shared.store.settle(&ImageKey::new(&viewer.source, path));
    }
    let mut tasks = vec![files_changed(win, shared, failed)];
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    viewer.failed_loads.retain(|path, _| !paths.contains(path));
    viewer.forget_thumbs(paths);
    // What is still outdated has no new thumbnail yet, so the saved one is old.
    let outdated = |path: &&PathBuf| shared.thumbs.is_outdated(&thumb_key(&viewer.source, path));
    let outdated = paths.iter().filter(outdated).cloned().collect();
    let purge = purge_disk_thumbs(&shared.pipeline, outdated);
    let galleries = crate::components::gallery::files_changed(shared, paths, lost);
    let refresh = refresh_thumbs(win, shared);
    tasks.push(purge.chain(Task::batch([refresh, galleries])));
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let current = viewer.nav.current().to_path_buf();
    if !paths.contains(&current) {
        return Task::batch(tasks);
    }
    if matches!(viewer.displayed, DisplayedImage::Error(_)) {
        // A move that is waiting for its image leaves this one anyway.
        if viewer.pending_nav.is_none() {
            let cursor = viewer.nav.cursor();
            tasks.push(complete_navigation(win, shared, cursor, false));
        }
    } else {
        if viewer.exif.as_ref().is_some_and(|(p, _)| *p == current) {
            tasks.push(load_exif(viewer, current.clone()));
        }
        tasks.push(probe_size(viewer, current));
    }
    Task::batch(tasks)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::app::state::{LoadFailure, Session, Thumb, Viewer};
    use crate::app::test_support::{
        TestApp, cache_image, cache_thumb, empty_app, into_app, thumb, viewing_app,
    };
    use crate::app::update::media::{Message as MediaMessage, register_animation};
    use crate::app::{App, Envelope};
    use crate::media::MediaError;
    use crate::media::animation::{AnimatedImage, RawFrame};
    use crate::media::pipeline::{Source, ThumbUrgency};
    use crate::media::store::{AnimRam, RamImage};
    use crate::nav::Nav;
    use crate::ui::image_surface::{Keepalive, test_keepalive};

    const PATH: &str = "folder/a.png";

    fn key() -> ImageKey {
        ImageKey::new(&Source::Fs, Path::new(PATH))
    }

    /// Show `PATH` at 2x2, zoomed and panned by hand.
    fn show(viewer: &mut Viewer) {
        viewer.displayed = DisplayedImage::Full {
            original_size: (2, 2),
        };
        viewer.displayed_path = Some(PATH.into());
        (viewer.zoom, viewer.manual_zoom, viewer.pan) = (3.0, true, (5.0, 6.0));
    }

    /// Two windows showing the same image.
    fn two_windows() -> (App, [iced::window::Id; 2]) {
        let mut first = viewing_app(&[PATH, "folder/b.png"], 0);
        cache_image(&mut first, PATH);
        show(first.viewer_mut().unwrap());
        let nav = Nav::new(vec![PATH.into()], Path::new(PATH)).unwrap();
        let mut viewer = Viewer::new(nav, Source::Fs, crate::anim::AnimPlayer::new());
        let (lease, _) = first
            .shared
            .store
            .request(key(), PATH.into(), Source::Fs, Tier::Full);
        viewer.cache.insert(PATH.into(), lease);
        show(&mut viewer);
        let mut second = empty_app().window;
        second.session = Session::Viewing(Box::new(viewer));
        let (mut app, id) = into_app(first);
        let other = second.id;
        app.windows.insert(other, second);
        (app, [id, other])
    }

    /// One window playing a 4x2 animation.
    fn playing() -> (App, iced::window::Id) {
        let mut app = viewing_app(&[PATH], 0);
        let TestApp { window, shared } = &mut app;
        let viewer = window.viewer_mut().unwrap();
        let store = &mut shared.anim_store;
        let _ = register_animation(viewer, store, key(), Path::new(PATH), animation(4, 2));
        let (mut app, id) = into_app(app);
        first_frame(&mut app, id);
        (app, id)
    }

    fn animation(width: u32, height: u32) -> AnimRam {
        let frame = RawFrame {
            left: 0,
            top: 0,
            width,
            height,
            pixels: vec![0; (width * height * 4) as usize],
            dispose: gif::DisposalMethod::Keep,
            delay: Duration::from_millis(100),
        };
        AnimRam {
            frames: Arc::new(AnimatedImage {
                width,
                height,
                frames: vec![frame.clone(), frame],
                thumbnail: None,
            }),
            decode_time: None,
        }
    }

    fn viewer(app: &App, id: iced::window::Id) -> &Viewer {
        app.windows[&id].viewer().unwrap()
    }

    fn texture(app: &App, id: iced::window::Id) -> Keepalive {
        viewer(app, id).cache[Path::new(PATH)].texture().unwrap()
    }

    fn send(app: &mut App, id: iced::window::Id, message: MediaMessage) {
        let _ = crate::app::update(app, Envelope::Win(id, message.into()));
    }

    fn change(app: &mut App, id: iced::window::Id) {
        send(app, id, MediaMessage::FilesChanged(changes([PATH.into()])));
    }

    fn settle(app: &mut App, id: iced::window::Id) {
        send(app, id, MediaMessage::FilesSettled(changes([PATH.into()])));
    }

    fn changes(files: impl IntoIterator<Item = PathBuf>) -> Changes {
        Changes {
            files: files.into_iter().collect(),
            lost: false,
        }
    }

    fn thumb_loaded(path: &Path, result: Result<Thumb, MediaError>) -> MediaMessage {
        MediaMessage::ThumbLoaded {
            source: Source::Fs,
            path: path.into(),
            urgency: ThumbUrgency::Background,
            renews: true,
            result,
        }
    }

    fn loads_thumb(app: &App, id: iced::window::Id) -> bool {
        let loading = &viewer(app, id).in_flight_thumbs;
        loading.contains(Path::new(PATH))
    }

    fn decoded(app: &mut App, id: iced::window::Id, width: u32, height: u32) {
        let pixels = vec![0; (width * height * 4) as usize];
        let message = MediaMessage::Decoded {
            key: key(),
            path: PATH.into(),
            ram: Box::new(RamImage {
                handle: iced::widget::image::Handle::from_rgba(width, height, pixels),
                original_size: (width, height),
                decode_time: None,
            }),
            thumb: Some(thumb(9, 9)),
        };
        send(app, id, message);
    }

    fn animation_decoded(app: &mut App, id: iced::window::Id, ram: AnimRam) {
        let message = MediaMessage::AnimDecoded {
            key: key(),
            path: PATH.into(),
            anim: ram.frames,
            decode_time: Duration::ZERO,
            thumb: None,
        };
        send(app, id, message);
    }

    fn failed(app: &mut App, id: iced::window::Id, err: MediaError) {
        let message = MediaMessage::DecodeFailed {
            key: key(),
            path: PATH.into(),
            err,
        };
        send(app, id, message);
    }

    fn uploaded(app: &mut App, id: iced::window::Id) {
        let message = MediaMessage::TextureReady {
            key: key(),
            tier: Tier::Full,
            texture: test_keepalive(),
        };
        send(app, id, message);
    }

    fn first_frame(app: &mut App, id: iced::window::Id) {
        let frame = crate::anim::AnimMessage::FrameAllocated(PATH.into(), Some(test_keepalive()));
        let _ = crate::app::update(app, Envelope::Win(id, Message::Anim(frame)));
    }

    #[test]
    fn every_window_keeps_the_old_image_and_its_view_until_the_new_one_is_up() {
        let (mut app, ids) = two_windows();
        let old = texture(&app, ids[0]);
        for id in ids {
            change(&mut app, id);
        }
        decoded(&mut app, ids[0], 2, 2);
        for id in ids {
            assert!(Arc::ptr_eq(&texture(&app, id), &old));
        }
        uploaded(&mut app, ids[0]);
        for id in ids {
            assert!(!Arc::ptr_eq(&texture(&app, id), &old));
            let viewer = viewer(&app, id);
            assert_eq!((viewer.zoom, viewer.pan), (3.0, (5.0, 6.0)));
        }
        let shown = app.shared.thumbs.peek(Path::new(PATH)).unwrap();
        assert_eq!(shown.original_size, (9, 9));
    }

    #[test]
    fn new_dimensions_fit_the_view_again_once_they_show() {
        let (mut app, ids) = two_windows();
        change(&mut app, ids[0]);
        decoded(&mut app, ids[0], 1600, 1200);
        for id in ids {
            let viewer = viewer(&app, id);
            assert_eq!(viewer.displayed.original_size(), Some((2, 2)));
            assert_eq!(viewer.zoom, 3.0);
        }
        uploaded(&mut app, ids[0]);
        for id in ids {
            let viewer = viewer(&app, id);
            assert_eq!(viewer.displayed.original_size(), Some((1600, 1200)));
            assert_eq!((viewer.zoom, viewer.pan), (0.5, (0.0, 0.0)));
            assert!(!viewer.manual_zoom);
        }
    }

    #[test]
    fn a_half_written_file_changes_nothing_on_screen() {
        let (mut app, ids) = two_windows();
        let old = texture(&app, ids[0]);
        for err in [
            MediaError::Decode("cut short".into()),
            MediaError::Read("in use".into()),
            MediaError::Unsupported,
        ] {
            change(&mut app, ids[0]);
            failed(&mut app, ids[0], err);
            let viewer = viewer(&app, ids[0]);
            assert!(matches!(viewer.displayed, DisplayedImage::Full { .. }));
            assert!(viewer.failed_loads.is_empty());
            assert!(Arc::ptr_eq(&texture(&app, ids[0]), &old));
            // The rest of the save only makes it wait.
            change(&mut app, ids[0]);
            assert!(app.shared.store.is_stale(&key()));
            settle(&mut app, ids[0]);
            assert!(!app.shared.store.is_stale(&key()));
        }
        decoded(&mut app, ids[0], 2, 2);
        uploaded(&mut app, ids[0]);
        assert!(!Arc::ptr_eq(&texture(&app, ids[0]), &old));
    }

    #[test]
    fn a_file_that_would_not_open_is_tried_again_when_the_folder_settles() {
        for path in [PATH, "folder/a.mp4"] {
            let mut app = viewing_app(&[path], 0);
            let err = MediaError::Decode("cut short".into());
            let failure = LoadFailure::new(Path::new(path), err);
            let viewer = app.viewer_mut().unwrap();
            viewer.failed_loads.insert(path.into(), failure.clone());
            viewer.displayed = DisplayedImage::Error(failure);
            viewer.displayed_path = Some(path.into());
            let paths = HashSet::from([path.into()]);
            let _ = files_settled(&mut app.window, &mut app.shared, &paths, false);
            let viewer = app.viewer().unwrap();
            assert!(!matches!(viewer.displayed, DisplayedImage::Error(_)));
            assert!(viewer.failed_loads.is_empty());
        }
    }

    #[test]
    fn a_changed_animation_keeps_its_frame_until_the_new_one_is_up() {
        let (mut app, id) = playing();
        change(&mut app, id);
        failed(&mut app, id, MediaError::Decode("cut short".into()));
        assert!(viewer(&app, id).failed_loads.is_empty());
        settle(&mut app, id);
        let new = animation(8, 8);
        animation_decoded(&mut app, id, new.clone());
        let player = &viewer(&app, id).anim_player;
        assert!(player.current_texture().is_some());
        let frames = player.lease(Path::new(PATH)).unwrap().texture().unwrap();
        assert!(Arc::ptr_eq(&frames, &new.frames));
        first_frame(&mut app, id);
        let shown = viewer(&app, id).displayed.original_size();
        assert_eq!(shown, Some((8, 8)));
    }

    #[test]
    fn an_animation_that_could_not_be_read_is_tried_again_when_the_folder_settles() {
        let (mut app, id) = playing();
        let requested = |app: &App| {
            let lease = &viewer(app, id).cache[Path::new(PATH)];
            app.shared.store.tracks(lease)
        };
        change(&mut app, id);
        failed(&mut app, id, MediaError::Read("in use".into()));
        assert!(!requested(&app));
        settle(&mut app, id);
        assert!(requested(&app));
    }

    /// A window showing an older 2x2 version of `path`, with another photo next
    /// to it, and the bytes of a 64x48 JPEG to save over it.
    fn jpeg_to_save(path: &Path) -> (TestApp, Vec<u8>) {
        let next = path.with_file_name("next.jpg");
        let names = [path, &next].map(|path| path.to_str().unwrap());
        let mut app = viewing_app(&names, 0);
        cache_image(&mut app, names[0]);
        let viewer = app.viewer_mut().unwrap();
        viewer.displayed = DisplayedImage::Full {
            original_size: (2, 2),
        };
        viewer.displayed_path = Some(path.into());
        let picture = image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 5) as u8, (x * y) as u8])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        let whole = out.into_inner();
        std::fs::write(next, &whole).unwrap();
        (app, whole)
    }

    /// Run `task` and all that follows from it, then return the size of the
    /// version of `path` that shows. An upload needs a GPU, so one that was asked
    /// for only reports that it finished.
    async fn shown_after(app: &mut TestApp, task: Task<Message>, path: &Path) -> (u32, u32) {
        run(app, task).await;
        let shown = app.shared.store.ram(&ImageKey::new(&Source::Fs, path));
        shown.unwrap().original_size
    }

    async fn run(app: &mut TestApp, task: Task<Message>) {
        use crate::app::update::media::update;
        use iced::futures::StreamExt;
        let mut tasks = vec![task];
        while let Some(task) = tasks.pop() {
            let Some(mut stream) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while let Some(action) = stream.next().await {
                let iced_runtime::Action::Output(Message::Media(message)) = action else {
                    continue;
                };
                let uploads = match &message {
                    MediaMessage::Decoded { key, path, .. } => Some((key.clone(), path.clone())),
                    _ => None,
                };
                let next = update(&mut app.window, &mut app.shared, message);
                let Some((key, path)) = uploads else {
                    tasks.push(next);
                    continue;
                };
                if next.units() > 0 {
                    let message = MediaMessage::TextureReady {
                        key,
                        tier: app.viewer().unwrap().cache[&path].want(),
                        texture: test_keepalive(),
                    };
                    tasks.push(update(&mut app.window, &mut app.shared, message));
                }
            }
        }
    }

    #[tokio::test]
    async fn a_jpeg_saved_in_pieces_never_shows_a_part_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let len = jpeg_to_save(&path).1.len();
        for part in [0, 20, len / 2, len - 1, len] {
            let (mut app, whole) = jpeg_to_save(&path);
            std::fs::write(&path, &whole[..part]).unwrap();
            let task = files_changed(&mut app.window, &mut app.shared, [path.clone()]);
            let expected = if part == whole.len() {
                (64, 48)
            } else {
                (2, 2)
            };
            assert_eq!(shown_after(&mut app, task, &path).await, expected);
            assert!(app.viewer().unwrap().failed_loads.is_empty());
            let paths = HashSet::from([path.clone()]);
            let task = files_settled(&mut app.window, &mut app.shared, &paths, false);
            assert_eq!(shown_after(&mut app, task, &path).await, expected);
        }
    }

    #[tokio::test]
    async fn a_file_readable_only_after_its_last_change_still_shows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let (mut app, whole) = jpeg_to_save(&path);
        // Nothing to read yet, as when the writer still has the file locked.
        let task = files_changed(&mut app.window, &mut app.shared, [path.clone()]);
        assert_eq!(shown_after(&mut app, task, &path).await, (2, 2));
        std::fs::write(&path, &whole).unwrap();
        let paths = HashSet::from([path.clone()]);
        let task = files_settled(&mut app.window, &mut app.shared, &paths, false);
        assert_eq!(shown_after(&mut app, task, &path).await, (64, 48));
    }

    /// Keep every other program from opening the file, as some do while saving.
    #[cfg(windows)]
    fn lock(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).share_mode(0).open(path).unwrap()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_locked_photo_keeps_its_old_version_until_the_writer_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let (mut app, whole) = jpeg_to_save(&path);
        std::fs::write(&path, &whole).unwrap();
        let locked = lock(&path);
        let paths = HashSet::from([path.clone()]);
        let task = files_changed(&mut app.window, &mut app.shared, [path.clone()]);
        assert_eq!(shown_after(&mut app, task, &path).await, (2, 2));
        let task = files_settled(&mut app.window, &mut app.shared, &paths, false);
        assert_eq!(shown_after(&mut app, task, &path).await, (2, 2));
        assert!(app.viewer().unwrap().failed_loads.is_empty());
        drop(locked);
        let task = files_settled(&mut app.window, &mut app.shared, &paths, false);
        assert_eq!(shown_after(&mut app, task, &path).await, (64, 48));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_photo_opened_while_locked_loads_once_the_writer_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let (mut app, whole) = jpeg_to_save(&path);
        app.viewer_mut().unwrap().cache.clear();
        let _ = app.shared.store.pump();
        app.viewer_mut().unwrap().displayed = DisplayedImage::None;
        std::fs::write(&path, &whole).unwrap();
        let locked = lock(&path);
        let task = complete_navigation(&mut app.window, &mut app.shared, 0, true);
        run(&mut app, task).await;
        let viewer = app.viewer().unwrap();
        assert!(matches!(viewer.displayed, DisplayedImage::Error(_)));
        drop(locked);
        let paths = HashSet::from([path.clone()]);
        let task = files_settled(&mut app.window, &mut app.shared, &paths, false);
        assert_eq!(shown_after(&mut app, task, &path).await, (64, 48));
        assert!(app.viewer().unwrap().failed_loads.is_empty());
    }

    /// Come back to `path` from another window or from the next photo, and
    /// return the size of the version that shows.
    async fn come_back(app: &mut TestApp, from_window: bool, path: &Path) -> (u32, u32) {
        use crate::app::update::window;
        if from_window {
            // Sorting like File Explorer would ask the real one on focus.
            #[cfg(windows)]
            {
                app.shared.config.standard.display.explorer_sort = false;
            }
            app.window.focused = false;
            let focused = window::Message::Focused(true);
            let task = window::update(&mut app.window, &mut app.shared, focused);
            return shown_after(app, task, path).await;
        }
        let task = complete_navigation(&mut app.window, &mut app.shared, 1, true);
        shown_after(app, task, path).await;
        let task = complete_navigation(&mut app.window, &mut app.shared, 0, true);
        shown_after(app, task, path).await
    }

    #[tokio::test]
    async fn a_photo_that_stayed_locked_is_tried_again_on_coming_back_to_it() {
        for from_window in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.jpg");
            let (mut app, whole) = jpeg_to_save(&path);
            // Nothing to read, as when the writer keeps the file locked.
            let task = files_changed(&mut app.window, &mut app.shared, [path.clone()]);
            assert_eq!(shown_after(&mut app, task, &path).await, (2, 2));

            assert_eq!(come_back(&mut app, from_window, &path).await, (2, 2));
            let viewer = app.viewer().unwrap();
            assert!(matches!(viewer.displayed, DisplayedImage::Full { .. }));
            assert!(!viewer.failed_loads.contains_key(&path));

            std::fs::write(&path, &whole).unwrap();
            assert_eq!(come_back(&mut app, from_window, &path).await, (64, 48));
        }
    }

    #[tokio::test]
    async fn coming_back_to_a_photo_that_loaded_fine_does_not_read_it_again() {
        for from_window in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.jpg");
            let (mut app, whole) = jpeg_to_save(&path);
            // No change was reported, so only a needless read could find this.
            std::fs::write(&path, &whole).unwrap();
            assert_eq!(come_back(&mut app, from_window, &path).await, (2, 2));
        }
    }

    #[test]
    fn an_animation_that_changes_while_decoding_is_decoded_again() {
        let (mut app, id) = playing();
        change(&mut app, id);
        change(&mut app, id);
        animation_decoded(&mut app, id, animation(4, 2));
        // The still store decodes for both kinds, so its lease is the request.
        assert!(viewer(&app, id).cache.contains_key(Path::new(PATH)));
        animation_decoded(&mut app, id, animation(4, 2));
        assert!(viewer(&app, id).cache.is_empty());
    }

    #[test]
    fn a_still_can_become_an_animation_and_back() {
        let (mut app, ids) = two_windows();
        change(&mut app, ids[0]);
        animation_decoded(&mut app, ids[0], animation(4, 2));
        for id in ids {
            first_frame(&mut app, id);
            let shown = &viewer(&app, id).displayed;
            assert!(matches!(shown, DisplayedImage::Animated { .. }));
        }
        for id in ids {
            change(&mut app, id);
        }
        decoded(&mut app, ids[0], 6, 6);
        uploaded(&mut app, ids[0]);
        for id in ids {
            let viewer = viewer(&app, id);
            assert!(matches!(
                viewer.displayed,
                DisplayedImage::Full {
                    original_size: (6, 6)
                }
            ));
            assert!(!viewer.anim_player.has_cached(Path::new(PATH)));
        }
    }

    #[test]
    fn a_window_that_hears_of_the_change_late_still_follows() {
        let (mut app, ids) = two_windows();
        change(&mut app, ids[0]);
        animation_decoded(&mut app, ids[0], animation(4, 2));
        for id in ids {
            first_frame(&mut app, id);
        }
        change(&mut app, ids[0]);
        decoded(&mut app, ids[0], 6, 6);
        uploaded(&mut app, ids[0]);
        let animated = |app: &App| {
            matches!(
                viewer(app, ids[1]).displayed,
                DisplayedImage::Animated { .. }
            )
        };
        assert!(animated(&app));
        change(&mut app, ids[1]);
        decoded(&mut app, ids[1], 6, 6);
        uploaded(&mut app, ids[1]);
        assert!(!animated(&app));
        assert!(viewer(&app, ids[1]).has_resident_texture(Path::new(PATH)));
    }

    #[test]
    fn a_thumbnail_stays_until_its_renewal_lands() {
        let mut app = viewing_app(&["folder/other.png", PATH], 0);
        cache_thumb(&mut app, PATH, 2, 2);
        let (mut app, id) = into_app(app);
        let landed = |result| thumb_loaded(Path::new(PATH), result);
        change(&mut app, id);
        settle(&mut app, id);
        // A jump to another part of the folder cancels what is queued.
        send(&mut app, id, landed(Err(MediaError::Cancelled)));
        assert!(loads_thumb(&app, id));
        assert!(app.shared.thumbs.contains(Path::new(PATH)));
        send(&mut app, id, landed(Ok(thumb(3, 3))));
        assert!(!loads_thumb(&app, id));
        let shown = app.shared.thumbs.peek(Path::new(PATH)).unwrap();
        assert_eq!(shown.original_size, (3, 3));
    }

    #[test]
    fn a_changed_file_nothing_was_loaded_from_starts_no_decode() {
        for cursor in [0, 1] {
            let (mut app, id) = into_app(viewing_app(&["folder/other.png", PATH], cursor));
            change(&mut app, id);
            settle(&mut app, id);
            assert!(viewer(&app, id).cache.is_empty());
            assert!(viewer(&app, id).in_flight.is_empty());
        }
    }

    #[test]
    fn a_save_costs_one_decode_and_no_thumbnail_job() {
        let (mut app, ids) = two_windows();
        change(&mut app, ids[0]);
        decoded(&mut app, ids[0], 2, 2);
        uploaded(&mut app, ids[0]);
        settle(&mut app, ids[0]);
        assert!(!app.shared.thumbs.is_outdated(Path::new(PATH)));
        assert!(!loads_thumb(&app, ids[0]));
        assert!(viewer(&app, ids[0]).in_flight.is_empty());
    }

    /// Two windows on a folder whose files all have a 2x2 thumbnail.
    fn windows_with_thumbs(names: &[&str]) -> (App, [iced::window::Id; 2]) {
        let mut first = viewing_app(names, 0);
        for name in names {
            cache_thumb(&mut first, name, 2, 2);
        }
        let second = viewing_app(names, 0).window;
        let (mut app, id) = into_app(first);
        let other = second.id;
        app.windows.insert(other, second);
        (app, [id, other])
    }

    #[test]
    fn a_batch_of_changed_thumbnails_goes_through_the_queue_once() {
        let names: Vec<String> = (0..12).map(|i| format!("folder/{i:02}.png")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut app, ids) = windows_with_thumbs(&names);
        let all = || changes(names.iter().map(PathBuf::from));
        for id in ids {
            send(&mut app, id, MediaMessage::FilesChanged(all()));
        }
        for id in ids {
            send(&mut app, id, MediaMessage::FilesSettled(all()));
        }
        for id in ids {
            assert_eq!(viewer(&app, id).in_flight_thumbs.len(), 3);
        }
        let mut renewed = Vec::new();
        let mut running = Vec::new();
        let mut moves = [6, 11].into_iter();
        loop {
            for id in ids {
                for path in &viewer(&app, id).in_flight_thumbs {
                    if !running.contains(&(id, path.clone())) {
                        assert!(running.iter().all(|(_, other)| other != path));
                        running.push((id, path.clone()));
                    }
                }
            }
            // A jump to another part of the folder cancels every running job.
            if let Some(index) = moves.next() {
                let before = app.shared.pipeline.thumb_generation();
                let win = app.windows.get_mut(&ids[0]).unwrap();
                let _ = complete_navigation(win, &mut app.shared, index, true);
                assert_ne!(app.shared.pipeline.thumb_generation(), before);
                for (id, path) in std::mem::take(&mut running) {
                    let cancelled = thumb_loaded(&path, Err(MediaError::Cancelled));
                    send(&mut app, id, cancelled);
                }
                continue;
            }
            let Some((id, path)) = running.pop() else {
                break;
            };
            send(&mut app, id, thumb_loaded(&path, Ok(thumb(3, 3))));
            renewed.push(path);
        }
        renewed.sort();
        assert_eq!(renewed, names.iter().map(PathBuf::from).collect::<Vec<_>>());
        for name in names {
            let shown = app.shared.thumbs.peek(Path::new(name)).unwrap();
            assert_eq!(shown.original_size, (3, 3));
        }
    }

    #[test]
    fn a_renewal_its_window_lost_is_left_to_the_others() {
        let (mut app, ids) = windows_with_thumbs(&["folder/other.png", PATH]);
        change(&mut app, ids[0]);
        settle(&mut app, ids[0]);
        assert!(loads_thumb(&app, ids[0]));
        settle(&mut app, ids[1]);
        assert!(!loads_thumb(&app, ids[1]));
        app.windows.remove(&ids[0]);
        let landed = thumb_loaded(Path::new(PATH), Ok(thumb(3, 3)));
        send(&mut app, ids[0], landed);
        settle(&mut app, ids[1]);
        assert!(loads_thumb(&app, ids[1]));
    }

    #[test]
    fn a_thumbnail_of_a_locked_file_is_renewed_when_its_folder_opens_again() {
        let (mut app, ids) = windows_with_thumbs(&["folder/other.png", PATH]);
        change(&mut app, ids[0]);
        settle(&mut app, ids[0]);
        let locked = MediaError::Read("in use".into());
        send(&mut app, ids[0], thumb_loaded(Path::new(PATH), Err(locked)));
        // Not over and over.
        assert!(!loads_thumb(&app, ids[0]));
        let reopened = app.windows.get_mut(&ids[1]).unwrap();
        let _ = refresh_thumbs(reopened, &mut app.shared);
        assert!(loads_thumb(&app, ids[1]));
    }

    #[test]
    fn a_cancelled_decode_leaves_the_thumbnail_to_the_queue() {
        let mut app = viewing_app(&["folder/other.png", PATH], 0);
        cache_thumb(&mut app, "folder/other.png", 2, 2);
        cache_thumb(&mut app, PATH, 2, 2);
        cache_image(&mut app, PATH);
        let (mut app, id) = into_app(app);
        change(&mut app, id);
        settle(&mut app, id);
        // The decode brings it along.
        assert!(!loads_thumb(&app, id));
        let viewer = app.windows.get_mut(&id).unwrap().viewer_mut().unwrap();
        viewer.cache.clear();
        failed(&mut app, id, MediaError::Cancelled);
        assert!(loads_thumb(&app, id));
    }

    #[cfg(feature = "disk-thumbs")]
    #[tokio::test]
    async fn a_cancelled_thumbnail_of_an_unchanged_file_keeps_its_saved_copy() {
        use crate::media::disk_thumbs::DiskThumbs;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let (mut app, whole) = jpeg_to_save(&path);
        std::fs::write(&path, &whole).unwrap();
        cache_thumb(&mut app, path.to_str().unwrap(), 2, 2);
        cache_thumb(
            &mut app,
            dir.path().join("next.jpg").to_str().unwrap(),
            2,
            2,
        );
        let disk = DiskThumbs::at(dir.path().join("saved"));
        app.shared.pipeline = crate::media::pipeline::Pipeline::new(Some(disk.clone()));
        let urgency = ThumbUrgency::Background;
        let pipeline = &app.shared.pipeline;
        let load = pipeline.load_thumb(Source::Fs, path.clone(), urgency, 0, false, false);
        load.await.unwrap();
        let stamp = Source::Fs.stamp(&path).unwrap();
        let saved = || disk.refresh(dir.path(), path.file_name().unwrap(), stamp);
        assert!(saved());
        let message = MediaMessage::ThumbLoaded {
            source: Source::Fs,
            path: path.clone(),
            urgency,
            renews: false,
            result: Err(MediaError::Cancelled),
        };
        let task = crate::app::update::media::update(&mut app.window, &mut app.shared, message);
        run(&mut app, task).await;
        assert!(saved());
    }

    #[test]
    fn lost_events_count_every_loaded_image_as_changed() {
        let mut app = viewing_app(&["folder/b.png", PATH, "folder/c.gif"], 0);
        cache_image(&mut app, "folder/b.png");
        cache_image(&mut app, PATH);
        let gif = Path::new("folder/c.gif");
        let TestApp { window, shared } = &mut app;
        let gif_key = ImageKey::new(&Source::Fs, gif);
        let (viewer, store) = (window.viewer_mut().unwrap(), &mut shared.anim_store);
        let _ = register_animation(viewer, store, gif_key, gif, animation(4, 2));
        let (mut app, id) = into_app(app);
        let lost = Changes {
            lost: true,
            ..Changes::default()
        };
        send(&mut app, id, MediaMessage::FilesChanged(lost.clone()));
        let viewer = self::viewer(&app, id);
        for path in ["folder/b.png", PATH] {
            assert!(viewer.in_flight.contains(Path::new(path)));
        }
        assert!(!viewer.anim_player.has_cached(gif));
        // One whose read failed is tried again like any other.
        failed(&mut app, id, MediaError::Read("in use".into()));
        send(&mut app, id, MediaMessage::FilesSettled(lost));
        assert!(self::viewer(&app, id).in_flight.contains(Path::new(PATH)));
    }

    #[test]
    fn a_new_animation_reaches_the_other_windows_when_its_own_closed_the_file() {
        for window_closes in [true, false] {
            let (mut app, id) = playing();
            // The other window shows a photo next to it.
            let mut other = viewing_app(&["folder/b.png", PATH], 0).window;
            let store = &mut app.shared.anim_store;
            let request = store.request(key(), PATH.into(), Source::Fs, Tier::InRam);
            let player = &mut other.viewer_mut().unwrap().anim_player;
            player.insert(PATH.into(), request.0);
            let other_id = other.id;
            app.windows.insert(other_id, other);

            change(&mut app, id);
            if window_closes {
                app.windows.remove(&id);
            } else {
                app.windows.get_mut(&id).unwrap().session = Session::Empty;
            }
            let new = animation(8, 8);
            animation_decoded(&mut app, id, new.clone());
            let player = &viewer(&app, other_id).anim_player;
            let frames = player.lease(Path::new(PATH)).unwrap().texture().unwrap();
            assert!(Arc::ptr_eq(&frames, &new.frames));
        }
    }

    #[test]
    fn a_second_save_survives_the_window_that_decodes_the_first() {
        let (mut app, id) = playing();
        let mut other = viewing_app(&[PATH], 0).window;
        let store = &mut app.shared.anim_store;
        let request = store.request(key(), PATH.into(), Source::Fs, Tier::InRam);
        let player = &mut other.viewer_mut().unwrap().anim_player;
        player.insert(PATH.into(), request.0);
        let other_id = other.id;
        app.windows.insert(other_id, other);
        change(&mut app, id);
        change(&mut app, id);
        app.windows.remove(&id);
        animation_decoded(&mut app, id, animation(4, 2));
        let other = viewer(&app, other_id);
        assert!(other.in_flight.contains(Path::new(PATH)));
    }

    #[test]
    fn a_texture_whose_window_closed_still_shows_at_its_size_elsewhere() {
        let (mut app, ids) = two_windows();
        change(&mut app, ids[0]);
        decoded(&mut app, ids[0], 6, 4);
        app.windows.remove(&ids[0]);
        uploaded(&mut app, ids[0]);
        let shown = viewer(&app, ids[1]).displayed.original_size();
        assert_eq!(shown, Some((6, 4)));
    }

    #[test]
    fn a_waiting_move_outlasts_the_file_it_leaves() {
        let mut app = viewing_app(&[PATH, "folder/b.png"], 0);
        let err = MediaError::Decode("cut short".into());
        let failure = LoadFailure::new(Path::new(PATH), err);
        let viewer = app.viewer_mut().unwrap();
        viewer.displayed = DisplayedImage::Error(failure);
        viewer.pending_nav = Some(1);
        let _ = files_settled(
            &mut app.window,
            &mut app.shared,
            &[PATH.into()].into(),
            false,
        );
        assert_eq!(app.viewer().unwrap().pending_nav, Some(1));
    }
}
