//! Thumbnail jobs for the filmstrip and for load placeholders.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use iced::Task;

use crate::app::state::{Thumb, ThumbJob, Viewer};
use crate::app::{App, Envelope, MediaMessage, Message, Shared, Window};
use crate::media::cache::ImageCache;
use crate::media::pipeline::{Pipeline, Source, ThumbUrgency, thumb_key};
use crate::media::{MediaError, ThumbData};

/// Where background thumbnailing should aim, as a `(center, range)` pair to
/// fan outward from: the cursor across the whole directory, or the visible row
/// alone once the cursor has scrolled off the filmstrip.
pub(crate) fn thumb_focus(
    viewer: &Viewer,
    viewport_w: f32,
    filmstrip_shown: bool,
) -> (usize, std::ops::Range<usize>) {
    let len = viewer.nav.len();
    let cursor = viewer.nav.cursor();
    if !filmstrip_shown
        || crate::components::filmstrip::cursor_on_screen(
            viewer.filmstrip_scroll_x,
            cursor,
            viewport_w,
        )
    {
        (cursor, 0..len)
    } else {
        let range =
            crate::components::filmstrip::visible_range(viewer.filmstrip_scroll_x, viewport_w, len);
        let center = range.start + (range.end - range.start) / 2;
        (center, range)
    }
}

/// Fire a thumbnail job for `path` unless a current one is cached, one is in
/// flight, or it is known to fail.
pub(crate) fn fire_thumb(
    pipeline: &Pipeline,
    thumbs: &mut ImageCache<Thumb>,
    viewer: &mut Viewer,
    path: PathBuf,
    urgency: ThumbUrgency,
) -> Task<Message> {
    let key = thumb_key(&viewer.source, &path);
    if (thumbs.contains(&key) && !thumbs.is_outdated(&key))
        || viewer.in_flight_thumbs.contains(&path)
        || viewer.failed_thumbs.contains(&path)
    {
        return Task::none();
    }
    let is_video = crate::video::is_video(&path);
    // A video thumbnail is an FFmpeg first-frame grab, which needs a real file
    // on disk, so videos inside archives get none.
    if is_video && !matches!(viewer.source, Source::Fs) {
        return Task::none();
    }

    // A full decode of this image is already in flight and will derive a
    // thumbnail. Only the cheap disk and prefix lookups are worth running.
    let cheap_only = viewer.in_flight.contains(&path);
    viewer.in_flight_thumbs.insert(path.clone());
    // Taking the mark keeps other windows from renewing it too.
    let renews = thumbs.take_outdated(&key);
    let generation = pipeline.thumb_generation();
    let load: Pin<Box<dyn Future<Output = Result<ThumbData, MediaError>> + Send>> = if is_video {
        Box::pin(pipeline.load_video_thumb(path.clone(), urgency, generation, renews))
    } else {
        Box::pin(pipeline.load_thumb(
            viewer.source.clone(),
            path.clone(),
            urgency,
            generation,
            cheap_only,
            renews,
        ))
    };
    let source = viewer.source.clone();
    Task::perform(load, move |result| {
        Message::Media(MediaMessage::ThumbLoaded {
            source: source.clone(),
            path: path.clone(),
            urgency,
            renews,
            result: result.map(Thumb::from),
        })
    })
}

/// Fire a first-frame thumbnail for an archive video from its just-extracted
/// temp `file`, keyed under the archive `entry`. The entry has no real path for
/// FFmpeg, so this reuses the file playback already wrote. `guard` keeps it
/// alive through the decode. Skips when a thumbnail is cached, in flight, or
/// known to fail. Background urgency, since the playing video covers the wait.
pub(crate) fn fire_archive_video_thumb(
    pipeline: &Pipeline,
    thumbs: &ImageCache<Thumb>,
    viewer: &mut Viewer,
    entry: PathBuf,
    file: PathBuf,
    guard: std::sync::Arc<crate::video::TempFileGuard>,
) -> Task<Message> {
    if thumbs.contains(&thumb_key(&viewer.source, &entry))
        || viewer.in_flight_thumbs.contains(&entry)
        || viewer.failed_thumbs.contains(&entry)
    {
        return Task::none();
    }

    viewer.in_flight_thumbs.insert(entry.clone());
    let source = viewer.source.clone();
    let load = pipeline.load_video_thumb_from_file(file, source.clone(), entry.clone());
    Task::perform(
        async move {
            // Hold the temp file open until the first-frame decode finishes,
            // even if playback navigated away and dropped its own guard.
            let _guard = guard;
            load.await
        },
        move |result| {
            Message::Media(MediaMessage::ThumbLoaded {
                source: source.clone(),
                path: entry.clone(),
                urgency: ThumbUrgency::Background,
                renews: false,
                result: result.map(Thumb::from),
            })
        },
    )
}

/// Put `path`'s thumbnail on disk without keeping it in memory.
fn prepare_thumb(pipeline: &Pipeline, viewer: &mut Viewer, path: PathBuf) -> Task<Message> {
    viewer.in_flight_thumbs.insert(path.clone());
    let generation = pipeline.thumb_generation();
    let source = viewer.source.clone();
    let prepare = pipeline.prepare_thumb(source.clone(), path.clone(), generation);
    Task::perform(prepare, move |result| {
        Message::Media(MediaMessage::ThumbPrepared {
            source: source.clone(),
            path: path.clone(),
            result,
        })
    })
}

/// Protect the prefetch window and the visible strip from eviction, so the
/// background walk never drops thumbs still on screen. Call it whenever they
/// change. The pins are one set, so other windows re-thumbnail on demand.
pub(crate) fn pin_thumbs(
    thumbs: &mut ImageCache<Thumb>,
    viewer: &Viewer,
    depth: usize,
    viewport_w: f32,
    filmstrip_shown: bool,
) {
    // Pin by the shared key, not the per-window path.
    let mut pinned: std::collections::HashSet<PathBuf> = viewer
        .pinned_paths(depth)
        .iter()
        .map(|p| thumb_key(&viewer.source, p))
        .collect();
    if filmstrip_shown {
        let visible = crate::components::filmstrip::visible_range(
            viewer.filmstrip_scroll_x,
            viewport_w,
            viewer.nav.len(),
        );
        pinned.extend(
            viewer.nav.files()[visible]
                .iter()
                .map(|p| thumb_key(&viewer.source, p)),
        );
    }
    thumbs.set_pinned(pinned);
}

/// Load the thumbnails a changed file list brings up.
pub(crate) fn refresh_thumbs(win: &mut Window, shared: &mut Shared) -> Task<Message> {
    let depth = shared.config.standard.browsing.prefetch_depth;
    let show_filmstrip = shared.config.standard.chrome.filmstrip;
    let window_w = win.strip_width();
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let thumbs = &mut shared.thumbs;
    pin_thumbs(thumbs, viewer, depth, window_w, show_filmstrip);
    Task::batch(fire_thumbnailer(
        &shared.pipeline,
        thumbs,
        viewer,
        3,
        window_w,
        show_filmstrip,
    ))
}

/// Start (or continue) background thumbnailing: up to `chains` jobs from the
/// current [`thumb_focus`].
pub(crate) fn fire_thumbnailer(
    pipeline: &Pipeline,
    thumbs: &mut ImageCache<Thumb>,
    viewer: &mut Viewer,
    chains: usize,
    viewport_w: f32,
    filmstrip_shown: bool,
) -> Vec<Task<Message>> {
    let has_disk = pipeline.disk().is_some();
    let mut tasks = Vec::new();
    // A gallery that is loading what is in view needs the lane more.
    if viewer
        .gallery
        .as_ref()
        .is_some_and(|gallery| gallery.loading)
    {
        return tasks;
    }
    for _ in 0..chains {
        let (center, range) = thumb_focus(viewer, viewport_w, filmstrip_shown);
        let Some(job) = viewer.next_thumb_job(thumbs, center, range, has_disk) else {
            break;
        };
        tasks.push(match job {
            ThumbJob::Load(path) => {
                fire_thumb(pipeline, thumbs, viewer, path, ThumbUrgency::Background)
            }
            ThumbJob::Prepare(path) => prepare_thumb(pipeline, viewer, path),
        });
    }
    tasks
}

/// Change the memory limit. A lower one drops the thumbs farthest from what
/// the windows show, a higher one starts loading more.
pub(crate) fn set_thumbnail_budget(app: &mut App, budget: usize) -> Vec<Task<Envelope>> {
    let App { shared, windows } = app;
    let thumbs = &mut shared.thumbs;
    let show = shared.config.standard.chrome.filmstrip;

    if budget > thumbs.budget() {
        thumbs.set_budget(budget);
        let mut tasks = Vec::new();
        for (id, win) in windows {
            let width = win.strip_width();
            // A running job continues the walk by itself.
            if let Some(viewer) = win.viewer_mut()
                && viewer.in_flight_thumbs.is_empty()
            {
                let jobs = fire_thumbnailer(&shared.pipeline, thumbs, viewer, 3, width, show);
                tasks.push(Envelope::wrap(*id, Task::batch(jobs)));
            }
        }
        return tasks;
    }

    // The latest in line are dropped last: every visible row, then what else is
    // near the focused window's image.
    let mut windows: Vec<&Window> = windows.values().collect();
    windows.sort_by_key(|win| win.focused);
    for visible_only in [false, true] {
        for win in &windows {
            let Some(viewer) = win.viewer() else {
                continue;
            };
            let width = win.strip_width();
            let (center, mut range) = thumb_focus(viewer, width, show);
            if visible_only && show {
                let scroll = viewer.filmstrip_scroll_x;
                let len = viewer.nav.len();
                range = crate::components::filmstrip::visible_range(scroll, width, len);
            }
            viewer.evict_farthest_first(thumbs, center, &range);
        }
    }
    thumbs.set_budget(budget);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{TestApp, viewing_app};

    #[test]
    fn archive_video_thumb_claims_the_slot_then_skips_when_present() {
        use crate::app::test_support::cache_thumb;

        let mut app = viewing_app(&["clip.mp4"], 0);
        let entry = PathBuf::from("clip.mp4");
        let file = PathBuf::from("extracted.mp4");
        let guard = crate::video::TempFileGuard::new(file.clone());

        // Fresh entry: the thumb job claims the in-flight slot.
        let _ = fire_archive_video_thumb(
            &app.shared.pipeline,
            &app.shared.thumbs,
            app.window.viewer_mut().unwrap(),
            entry.clone(),
            file.clone(),
            guard.clone(),
        );
        assert!(app.viewer().unwrap().in_flight_thumbs.contains(&entry));

        // Clear the slot, cache a thumb, and confirm a second fire skips.
        app.window
            .viewer_mut()
            .unwrap()
            .in_flight_thumbs
            .remove(&entry);
        cache_thumb(&mut app, "clip.mp4", 4, 2);
        let _ = fire_archive_video_thumb(
            &app.shared.pipeline,
            &app.shared.thumbs,
            app.window.viewer_mut().unwrap(),
            entry.clone(),
            file,
            guard,
        );
        assert!(!app.viewer().unwrap().in_flight_thumbs.contains(&entry));
    }

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{i:04}.png")).collect()
    }

    fn at_scroll(cursor: usize, scroll_x: f32) -> TestApp {
        let ns = names(50);
        let refs: Vec<&str> = ns.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, cursor);
        app.viewer_mut().unwrap().filmstrip_scroll_x = scroll_x;
        app
    }

    #[test]
    fn thumb_focus_follows_the_cursor_when_on_screen() {
        let app = at_scroll(2, 0.0);
        assert_eq!(thumb_focus(app.viewer().unwrap(), 800.0, true), (2, 0..50));
    }

    #[test]
    fn thumb_focus_switches_to_the_visible_row_off_screen() {
        let app = at_scroll(2, 3000.0);
        let (center, range) = thumb_focus(app.viewer().unwrap(), 800.0, true);
        let expected = crate::components::filmstrip::visible_range(3000.0, 800.0, 50);
        assert_eq!(range, expected);
        assert_eq!(center, expected.start + (expected.end - expected.start) / 2);
        assert_ne!(center, 2);
    }

    #[test]
    fn thumb_focus_ignores_the_scroll_when_the_filmstrip_is_hidden() {
        let app = at_scroll(2, 3000.0);
        assert_eq!(thumb_focus(app.viewer().unwrap(), 800.0, false), (2, 0..50));
    }

    /// Thumbnails the small test cache holds.
    const ROOM: usize = 40;
    const SIDE: u32 = crate::media::THUMB_DIM;

    /// A folder of `len` files on `cursor`, with a [`ROOM`] thumb cache.
    fn walking_app(len: usize, cursor: usize) -> TestApp {
        let ns = names(len);
        let refs: Vec<&str> = ns.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, cursor);
        app.shared.thumbs = ImageCache::new(ROOM * (SIDE * SIDE * 4) as usize);
        app.viewer_mut().unwrap().filmstrip_scroll_x =
            crate::components::filmstrip::open_offset(cursor, app.window.strip_width(), len);
        app
    }

    /// Run the walk until it has nothing left, completing each job at once.
    /// Returns the files loaded into memory and the ones only put on disk.
    fn finish_walk(app: &mut TestApp, has_disk: bool) -> (Vec<usize>, Vec<usize>) {
        let index = |p: &PathBuf| p.file_stem().unwrap().to_str().unwrap().parse().unwrap();
        let (mut loaded, mut prepared) = (Vec::new(), Vec::new());
        let strip_w = app.window.strip_width();
        let viewer = app.window.viewer_mut().unwrap();
        viewer.in_flight_thumbs.clear();
        loop {
            let (center, range) = thumb_focus(viewer, strip_w, true);
            let thumbs = &mut app.shared.thumbs;
            match viewer.next_thumb_job(thumbs, center, range, has_disk) {
                Some(ThumbJob::Load(path)) => {
                    loaded.push(index(&path));
                    let thumb = Thumb {
                        size: (SIDE, SIDE),
                        ..crate::app::test_support::thumb(1, 1)
                    };
                    let cost = thumb.byte_cost();
                    thumbs.insert(path, thumb, cost);
                }
                Some(ThumbJob::Prepare(path)) => {
                    prepared.push(index(&path));
                    viewer.prepared_thumbs.insert(path);
                }
                None => return (loaded, prepared),
            }
        }
    }

    fn go_to(app: &mut TestApp, index: usize) {
        let _ =
            crate::app::update::complete_navigation(&mut app.window, &mut app.shared, index, true);
    }

    fn cached(app: &TestApp) -> Vec<usize> {
        cached_in(&app.window, &app.shared.thumbs)
    }

    fn cached_in(win: &Window, thumbs: &ImageCache<Thumb>) -> Vec<usize> {
        let files = win.viewer().unwrap().nav.files();
        (0..files.len())
            .filter(|i| thumbs.contains(&files[*i]))
            .collect()
    }

    #[test]
    fn a_folder_past_the_budget_keeps_the_nearest_thumbs() {
        let mut app = walking_app(200, 100);
        let (loaded, prepared) = finish_walk(&mut app, false);
        assert_eq!(loaded.len(), ROOM);
        assert!(prepared.is_empty(), "nowhere to put the rest");
        assert_eq!(cached(&app), (81..=120).collect::<Vec<_>>());
    }

    #[test]
    fn switching_images_loads_only_what_comes_into_range() {
        let mut app = walking_app(200, 100);
        finish_walk(&mut app, false);
        for cursor in 101..=110 {
            go_to(&mut app, cursor);
            assert_eq!(finish_walk(&mut app, false).0, [cursor + 20]);
            assert_eq!(
                cached(&app),
                (cursor - 19..=cursor + 20).collect::<Vec<_>>(),
                "the farthest goes first"
            );
        }
    }

    #[test]
    fn a_folder_within_the_budget_loads_once() {
        let mut app = walking_app(ROOM, 5);
        assert_eq!(finish_walk(&mut app, true).0.len(), ROOM);
        go_to(&mut app, 30);
        assert_eq!(finish_walk(&mut app, true), (vec![], vec![]));
    }

    #[test]
    fn a_far_jump_refills_around_the_new_image() {
        let mut app = walking_app(200, 20);
        finish_walk(&mut app, false);
        go_to(&mut app, 150);
        finish_walk(&mut app, false);
        assert_eq!(cached(&app), (131..=170).collect::<Vec<_>>());
    }

    #[test]
    fn scrolling_away_drops_the_farthest_thumbs_first() {
        let mut app = walking_app(200, 100);
        finish_walk(&mut app, false);
        app.viewer_mut().unwrap().filmstrip_scroll_x = 0.0;
        let row = finish_walk(&mut app, false).0.len();
        let kept = cached(&app);
        let reach = (ROOM - row) / 2 - 1;
        assert!((0..row).all(|i| kept.contains(&i)), "{kept:?}");
        assert!(
            (100 - reach..=100 + reach).all(|i| kept.contains(&i)),
            "{kept:?}"
        );
    }

    #[test]
    fn every_file_is_prepared_once() {
        let mut app = walking_app(200, 100);
        let (loaded, mut prepared) = finish_walk(&mut app, true);
        assert_eq!(loaded.len(), ROOM);
        prepared.sort_unstable();
        assert_eq!(prepared, (0..200).collect::<Vec<_>>());

        go_to(&mut app, 101);
        assert_eq!(finish_walk(&mut app, true), (vec![121], vec![]));
        go_to(&mut app, 10);
        assert!(finish_walk(&mut app, true).1.is_empty());
    }

    #[test]
    fn moving_midway_does_not_repeat_prepared_files() {
        let mut app = walking_app(200, 100);
        let viewer = app.viewer_mut().unwrap();
        viewer
            .prepared_thumbs
            .extend((100..200).map(|i| PathBuf::from(format!("{i:04}.png"))));
        let mut prepared = finish_walk(&mut app, true).1;
        prepared.sort_unstable();
        assert_eq!(prepared, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn thumbs_loaded_before_the_store_was_on_get_saved() {
        let mut app = walking_app(200, 100);
        assert!(finish_walk(&mut app, false).1.is_empty());
        go_to(&mut app, 101);
        let prepared = finish_walk(&mut app, true).1;
        assert!((82..=121).all(|i| prepared.contains(&i)), "{prepared:?}");
    }

    #[test]
    fn files_added_later_are_prepared_too() {
        let mut app = walking_app(200, 100);
        finish_walk(&mut app, true);
        let mut files = app.viewer().unwrap().nav.files().to_vec();
        files.push("0200.png".into());
        app.viewer_mut().unwrap().nav.replace_files(files);
        assert_eq!(finish_walk(&mut app, true), (vec![], vec![200]));
    }

    #[test]
    fn jobs_in_flight_hold_their_room() {
        let mut app = walking_app(200, 100);
        let viewer = app.window.viewer_mut().unwrap();
        let mut picked = Vec::new();
        while let Some(ThumbJob::Load(path)) =
            viewer.next_thumb_job(&mut app.shared.thumbs, 100, 0..200, true)
        {
            viewer.in_flight_thumbs.insert(path.clone());
            picked.push(path);
        }
        assert_eq!(picked.len(), ROOM);
    }

    fn on_screen(win: &Window) -> std::ops::Range<usize> {
        let viewer = win.viewer().unwrap();
        crate::components::filmstrip::visible_range(
            viewer.filmstrip_scroll_x,
            win.strip_width(),
            viewer.nav.len(),
        )
    }

    /// Files no thumbnail is cached for among the ones on screen.
    fn blank_on_screen(app: &TestApp) -> Vec<usize> {
        let cached = cached(app);
        on_screen(&app.window)
            .filter(|i| !cached.contains(i))
            .collect()
    }

    #[test]
    fn opening_a_folder_after_browsing_another_fills_the_strip() {
        let mut app = walking_app(200, 100);
        go_to(&mut app, 101);
        finish_walk(&mut app, false);

        let files: Vec<PathBuf> = names(200)
            .iter()
            .map(|n| PathBuf::from("other").join(n))
            .collect();
        let nav = crate::nav::Nav::new(files.clone(), &files[100]).unwrap();
        let _ = crate::app::update::open_viewer(
            &mut app.window,
            &mut app.shared,
            nav,
            Source::Fs,
            false,
            None,
            None,
        );
        finish_walk(&mut app, false);
        assert_eq!(blank_on_screen(&app), [0; 0]);
    }

    /// Another order for [`walking_app`]'s files: scattered neighbors, with the
    /// current file moved by one place.
    fn scattered() -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = (0..200)
            .map(|i| i * 71 % 200)
            .filter(|i| *i != 101)
            .map(|i| PathBuf::from(format!("{i:04}.png")))
            .collect();
        files.insert(102, "0101.png".into());
        files
    }

    #[test]
    fn a_new_order_fills_the_strip_around_the_same_image() {
        let mut app = walking_app(200, 100);
        go_to(&mut app, 101);
        finish_walk(&mut app, false);
        let message = MediaMessage::Resorted(scattered());
        let _ = crate::app::update::media::update(&mut app.window, &mut app.shared, message);
        assert_eq!(app.viewer().unwrap().nav.cursor(), 102);
        finish_walk(&mut app, false);
        assert_eq!(blank_on_screen(&app), [0; 0]);
    }

    #[test]
    fn a_rescan_fills_the_strip_around_the_same_image() {
        let mut app = walking_app(200, 100);
        go_to(&mut app, 101);
        finish_walk(&mut app, false);
        let message = crate::app::OpenMessage::DirectoryRescanned("".into(), Some(scattered()));
        let _ = crate::app::update::open::update(&mut app.window, &mut app.shared, message);
        assert_eq!(app.viewer().unwrap().nav.cursor(), 102);
        finish_walk(&mut app, false);
        assert_eq!(blank_on_screen(&app), [0; 0]);
    }

    /// [`walking_app`] with the filmstrip on and room for the default limit.
    fn default_limit_app(len: usize, cursor: usize) -> TestApp {
        let mut app = walking_app(len, cursor);
        app.shared.config.standard.chrome.filmstrip = true;
        let resource = &app.shared.config.advanced.resource;
        app.shared.thumbs = ImageCache::new(resource.thumbnail_budget());
        app
    }

    /// Take on a memory limit edited in the config file.
    fn edit_limit(app: &mut crate::app::App, limit: &str) {
        let mut config = app.shared.config.clone();
        config.advanced.resource.thumbnail_memory_limit = limit.parse().unwrap();
        let _ = crate::app::update::apply_config(app, config);
    }

    /// [`edit_limit`] with a single window open.
    fn with_limit(app: TestApp, limit: &str) -> TestApp {
        let (mut app, id) = crate::app::test_support::into_app(app);
        edit_limit(&mut app, limit);
        let window = app.windows.remove(&id).unwrap();
        TestApp {
            shared: app.shared,
            window,
        }
    }

    /// The `count` files nearest to `center`.
    fn nearest(center: usize, count: usize) -> Vec<usize> {
        (center - (count - 1) / 2..=center + count / 2).collect()
    }

    /// Full-size thumbnails in the smallest limit of 32 MiB.
    const SMALLEST: usize = 128;

    #[test]
    fn the_smallest_limit_fills_a_wide_strip() {
        let mut app = with_limit(default_limit_app(400, 200), "0MB");
        app.window.window_size.width = 2560.0;
        go_to(&mut app, 200);
        finish_walk(&mut app, false);
        assert_eq!(cached(&app).len(), SMALLEST);
        assert_eq!(blank_on_screen(&app), [0; 0]);
    }

    #[test]
    fn a_lower_limit_keeps_the_nearest_thumbs() {
        let mut app = default_limit_app(300, 150);
        go_to(&mut app, 150);
        finish_walk(&mut app, false);
        // The current image is still on screen, near the edge.
        app.viewer_mut().unwrap().filmstrip_scroll_x += 350.0;

        let app = with_limit(app, "32MiB");
        assert_eq!(cached(&app), nearest(150, SMALLEST));
        assert_eq!(blank_on_screen(&app), [0; 0]);
    }

    #[test]
    fn a_lower_limit_keeps_every_strip_and_favors_the_focused_window() {
        let mut other = default_limit_app(200, 100).window;
        let files: Vec<PathBuf> = names(200)
            .iter()
            .map(|n| PathBuf::from("other").join(n))
            .collect();
        other.viewer_mut().unwrap().nav = crate::nav::Nav::new(files.clone(), &files[100]).unwrap();
        let other_id = other.id;
        let (mut app, id) = crate::app::test_support::into_app(default_limit_app(200, 100));
        app.windows.insert(other_id, other);
        let config = app.shared.config.clone();

        for focused in [id, other_id] {
            app.shared.config = config.clone();
            app.shared.thumbs = ImageCache::new(config.advanced.resource.thumbnail_budget());
            for (id, win) in &mut app.windows {
                win.focused = *id == focused;
                for path in win.viewer().unwrap().nav.files() {
                    let thumb = crate::app::test_support::thumb(1, 1);
                    let cost = (SIDE * SIDE * 4) as usize;
                    app.shared.thumbs.insert(path.clone(), thumb, cost);
                }
            }
            edit_limit(&mut app, "32MiB");
            for win in app.windows.values() {
                let row = on_screen(win);
                let kept = if win.focused {
                    nearest(100, SMALLEST - row.len())
                } else {
                    row.collect()
                };
                assert_eq!(cached_in(win, &app.shared.thumbs), kept);
            }
        }
    }

    #[test]
    fn a_raised_limit_loads_more_at_once() {
        let mut app = default_limit_app(300, 150);
        go_to(&mut app, 150);
        finish_walk(&mut app, false);
        let running = |app: &TestApp| app.viewer().unwrap().in_flight_thumbs.len();

        let app = with_limit(app, "32MiB");
        assert_eq!(running(&app), 0);
        let app = with_limit(app, "48MiB");
        assert_eq!(running(&app), 3);
        // A walk already running gets no extra jobs.
        let mut app = with_limit(app, "64MiB");
        assert_eq!(running(&app), 3);
        finish_walk(&mut app, false);
        assert_eq!(cached(&app), nearest(150, 2 * SMALLEST));
    }
}
