use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;
use iced::time::Instant;

use crate::anim::AnimPlayer;
use crate::app::state::{Direction, DisplayedImage, Session, Viewer};
use crate::app::{MediaMessage, Message, OpenMessage, Shared, Window};
use crate::config::{AppConfig, ZoomMode};
use crate::i18n::fl;
use crate::media::archive::{self, ArchiveIndex};
use crate::media::pipeline::{Source, ThumbUrgency};
use crate::media::store::{ImageKey, Tier};
use crate::nav::{self, Nav};

use super::NavTarget;
use super::media_tasks::{
    fire_exif, fire_load, fire_prefetch, fire_thumb, fire_thumbnailer, pin_thumbs, probe_size,
    show_loaded, show_placeholder_or_clear, stand_in, try_start_shared_anim,
};
use super::video_flow::start_video;

/// Re-sort the open folder by the configured key off-thread. Metadata
/// (date/size) is fetched only when the key needs it, archives use their
/// index and never touch the filesystem.
pub(crate) fn fire_resort(win: &Window, shared: &Shared) -> Task<Message> {
    fire_refresh(win, shared, false)
}

/// Shared settings also reach archives, but Explorer-only changes cannot
/// affect their order. Manual key/direction changes still apply to every source.
pub(crate) fn fire_resort_if_changed(
    win: &Window,
    shared: &Shared,
    before: &crate::config::DisplayConfig,
) -> Task<Message> {
    let Some(_viewer) = win.viewer() else {
        return Task::none();
    };
    let after = &shared.config.standard.display;
    let changed = before.sort_key != after.sort_key || before.sort_desc != after.sort_desc;
    #[cfg(windows)]
    let changed = changed
        || (before.explorer_sort != after.explorer_sort && matches!(_viewer.source, Source::Fs));
    if changed {
        fire_resort(win, shared)
    } else {
        Task::none()
    }
}

pub(super) fn fire_refresh(win: &Window, shared: &Shared, rescan_only: bool) -> Task<Message> {
    let Some(viewer) = win.viewer() else {
        return Task::none();
    };
    let display = shared.config.standard.display.clone();
    if viewer.sort_in_flight.get() {
        let changed = viewer
            .sort_settings
            .borrow()
            .as_ref()
            .is_some_and(|old| super::sorting_changed(old, &display));
        if !changed {
            viewer.sort_again.set(true);
            viewer
                .rescan_only
                .set(viewer.rescan_only.get() && rescan_only);
            return Task::none();
        }
        if let Some(cancel) = viewer.sort_cancel.borrow_mut().take() {
            let _ = cancel.send(());
        }
    }
    viewer.rescan_only.set(rescan_only);
    viewer.sort_in_flight.set(true);
    viewer.sort_again.set(false);
    *viewer.sort_settings.borrow_mut() = Some(display.clone());
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    *viewer.sort_cancel.borrow_mut() = Some(cancel);
    static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request = NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    viewer.sort_request.set(request);
    let revision = viewer.nav.revision();
    let dir = viewer
        .nav
        .current()
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let files = if viewer.scan_needed.get() {
        None
    } else {
        Some(crate::components::favorites::files_to_sort(viewer))
    };
    #[cfg(windows)]
    let explorer = ExplorerQuery {
        source: win.explorer_source,
        retry: viewer.explorer_sort_active,
    };
    let metadata = viewer
        .folder_watch
        .as_ref()
        .map(|watch| (watch.metadata.clone(), !rescan_only));
    let source = viewer.source.clone();
    // No Explorer window shows the favorites, so they follow the Sort menu.
    #[cfg(windows)]
    let display = crate::config::DisplayConfig {
        explorer_sort: display.explorer_sort && viewer.favorites.is_none(),
        ..display
    };
    let gate = viewer.sort_gate.clone();
    Task::perform(
        async move {
            let work = async move {
                let files = refresh_listing(files, dir, gate.clone()).await?;
                resolve_sort(
                    files,
                    source,
                    display,
                    Some(gate),
                    metadata,
                    #[cfg(windows)]
                    explorer,
                )
                .await
                .ok()
            };
            tokio::select! {
                result = work => result,
                _ = cancelled => None,
            }
        },
        move |result| {
            let (files, explorer_active) = match result {
                Some((files, active)) => (Some(files), active),
                None => (None, false),
            };
            Message::Media(MediaMessage::SortCompleted {
                files,
                request,
                revision,
                explorer_active,
            })
        },
    )
}

/// Sorting reuses navigation's list. Only a filesystem notification needs I/O.
async fn refresh_listing(
    known: Option<Vec<PathBuf>>,
    dir: PathBuf,
    gate: Arc<tokio::sync::Semaphore>,
) -> Option<Vec<PathBuf>> {
    if let Some(files) = known {
        return Some(files);
    }
    let permit = gate.acquire_owned().await.ok()?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        nav::scan_directory_unsorted(&dir).ok()
    })
    .await
    .ok()
    .flatten()
}

/// How to ask Explorer for its order.
#[cfg(windows)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ExplorerQuery {
    /// The window the open came from.
    pub source: Option<isize>,
    /// Ask again before giving up an order already in use.
    pub retry: bool,
}

/// Shell calls have their own bounded worker; manual sorts never wait for them.
pub(crate) async fn resolve_sort(
    files: Vec<PathBuf>,
    source: Source,
    display: crate::config::DisplayConfig,
    gate: Option<Arc<tokio::sync::Semaphore>>,
    metadata: Option<(Arc<nav::metadata::MetadataCache>, bool)>,
    #[cfg(windows)] explorer: ExplorerQuery,
) -> Result<(Vec<PathBuf>, bool), String> {
    let files = Arc::new(files);
    #[cfg(windows)]
    if display.explorer_sort
        && matches!(source, Source::Fs)
        && let Some(ordered) =
            crate::platform::explorer_sort::order(files.clone(), explorer.source, explorer.retry)
                .await
    {
        return Ok((ordered, true));
    }
    let permit = match gate {
        Some(gate) => gate.acquire_owned().await.ok(),
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        // A timed-out shell call may retain the snapshot. Any copy happens
        // under the worker permit, never while editing navigation on the UI.
        sort_files(
            Arc::unwrap_or_clone(files),
            &source,
            &display,
            metadata
                .as_ref()
                .map(|(cache, fresh)| (cache.as_ref(), *fresh)),
        )
    })
    .await
    .map_err(|error| error.to_string())
}

/// Resolve an order before publishing a file list. Called only on blocking workers.
pub(super) fn sort_files(
    files: Vec<PathBuf>,
    source: &Source,
    display: &crate::config::DisplayConfig,
    metadata: Option<(&nav::metadata::MetadataCache, bool)>,
) -> (Vec<PathBuf>, bool) {
    let key = display.sort_key;
    let desc = display.sort_desc;
    let needs_meta = matches!(
        key,
        crate::config::SortKey::DateModified | crate::config::SortKey::Size
    );
    if needs_meta
        && matches!(source, Source::Fs)
        && let Some((metadata, fresh)) = metadata
    {
        return (
            nav::sort_paths(metadata.read(files, fresh), key, desc),
            false,
        );
    }
    let entries: Vec<nav::FileMeta> = files
        .into_iter()
        .map(|path| {
            let (modified, size) = match (source, needs_meta) {
                (Source::Fs, true) => {
                    let meta = std::fs::metadata(&path).ok();
                    (
                        meta.as_ref().and_then(|m| m.modified().ok()),
                        meta.map(|m| m.len()).unwrap_or(0),
                    )
                }
                (Source::Archive(index), true) => (None, index.entry_size(&path).unwrap_or(0)),
                _ => (None, 0),
            };
            nav::FileMeta {
                path,
                modified,
                size,
            }
        })
        .collect();
    (nav::sort_paths(entries, key, desc), false)
}

/// Build a fresh viewer over `nav` and fire the initial loads.
/// `initial_sort` records a prepared order and whether Explorer supplied it;
/// when present, the first filmstrip and prefetch use it without a second sort.
pub(crate) fn open_viewer(
    win: &mut Window,
    shared: &mut Shared,
    nav: Nav,
    source: Source,
    opened_container: bool,
    initial_sort: Option<bool>,
    watch: Option<Arc<crate::app::folder_watch::FolderWatch>>,
) -> Task<Message> {
    crate::components::folder_panel::on_open(win, shared, &source);
    let window_id = win.id;
    let depth = shared.config.standard.browsing.prefetch_depth;
    let prefetch_vram = shared.config.advanced.resource.prefetch_vram;
    let window_w = win.strip_width();
    let view = win.viewport_size;
    let show_filmstrip = shared.config.standard.chrome.filmstrip;
    let pipeline = shared.pipeline.clone();

    let mut viewer = Viewer::new(nav, source, AnimPlayer::new());
    viewer.explorer_sort_active = initial_sort.unwrap_or(false);
    viewer.folder_watch = watch;
    viewer.video.starts_paused = std::mem::take(&mut win.video_waits);
    let current = viewer.nav.current().to_path_buf();
    let mut tasks = vec![probe_size(&mut viewer, current.clone())];

    if crate::video::is_video(&current) {
        tasks.push(start_video(
            &mut viewer,
            current,
            shared.config.standard.video.volume,
            shared.config.standard.video.muted,
            shared.config.standard.video.looping,
            shared.config.standard.video.hardware_decode,
        ));
    } else {
        tasks.push(fire_thumb(
            &pipeline,
            &mut shared.thumbs,
            &mut viewer,
            current.clone(),
            ThumbUrgency::Urgent,
        ));
        if let Some(anim_task) =
            try_start_shared_anim(&mut shared.anim_store, &mut viewer, &current)
        {
            // Another window already decoded this animation: play the shared
            // frames with no fresh decode, the same way a navigation onto it
            // would. The urgent thumb stands in until frame 0 allocates.
            viewer.pending_since = Some(Instant::now());
            tasks.push(anim_task.map(Message::Anim));
        } else {
            tasks.push(fire_load(
                window_id,
                &mut shared.store,
                &pipeline,
                &mut viewer,
                current.clone(),
                Tier::Full,
                view,
            ));
            // Another window may already hold this image resident: show it at
            // once, sharing the one texture with no fresh decode. Otherwise the
            // load above brings it in and the thumbnail blur stands in until
            // then.
            let key = ImageKey::new(&viewer.source, &current);
            let resident = viewer
                .cache
                .get(&current)
                .and_then(|lease| lease.texture())
                .is_some();
            if resident && let Some(ram) = shared.store.ram(&key) {
                let zoom_mode = shared.config.standard.display.zoom_mode;
                show_loaded(&mut viewer, &current, ram.original_size, zoom_mode, view);
            }
        }
    }
    // Set the scroll offset before the thumbnailer fires, so it reads the
    // cursor as on screen and fans from there, not from index 0.
    if shared.config.standard.chrome.filmstrip {
        let offset = crate::components::filmstrip::open_offset(
            viewer.nav.cursor(),
            window_w,
            viewer.nav.len(),
        );
        tasks.push(crate::components::filmstrip::scroll_strip(
            &mut viewer,
            window_id,
            offset,
        ));
    }

    pin_thumbs(&mut shared.thumbs, &viewer, depth, window_w, show_filmstrip);
    tasks.extend(fire_thumbnailer(
        &pipeline,
        &mut shared.thumbs,
        &mut viewer,
        3,
        window_w,
        show_filmstrip,
    ));
    // Prefetch after thumbnailing (see complete_navigation).
    tasks.extend(fire_prefetch(
        window_id,
        shared,
        &mut viewer,
        depth,
        view,
        prefetch_vram,
    ));

    let custom_sort = shared.config.standard.display.sort_key != crate::config::SortKey::Name
        || shared.config.standard.display.sort_desc;
    #[cfg(windows)]
    let custom_sort = custom_sort
        || (shared.config.standard.display.explorer_sort && matches!(viewer.source, Source::Fs));
    viewer.resort_to_first = opened_container && initial_sort.is_none() && custom_sort;
    win.session = Session::Viewing(Box::new(viewer));

    // Explorer-enabled opens arrive sorted. Other opens retain the existing
    // fast name-order path, followed by a custom sort when configured.
    if custom_sort && initial_sort.is_none() {
        tasks.push(fire_resort(win, shared));
    }
    if shared.config.standard.chrome.info {
        tasks.push(fire_exif(win, shared));
    }

    Task::batch(tasks)
}

/// Without this guard the scan would drop the file and the open fail later
/// with the opaque "start file not found in directory listing".
fn unsupported_file_message(path: &Path) -> Option<String> {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if AppConfig::is_supported_extension(ext) => None,
        Some(ext) => Some(fl!(
            "error-unsupported-extension",
            extension = ext.to_ascii_lowercase()
        )),
        None => Some(fl!("error-unsupported-type")),
    }
}

/// Opens the folder of `image` at that image. If it is gone, the folder opens at
/// its first one.
#[cfg(any(feature = "favorites", feature = "folder-panel"))]
pub(crate) fn open_at(win: &mut Window, shared: &Shared, image: PathBuf) -> Task<Message> {
    let opening_since = Instant::now();
    win.opening_since = Some(opening_since);
    let display = shared.config.standard.display.clone();
    let disk = shared.pipeline.disk();
    let target = async move {
        let kept = image.clone();
        tokio::task::spawn_blocking(move || match image.parent() {
            Some(folder) if !image.exists() => folder.to_path_buf(),
            _ => image,
        })
        .await
        .unwrap_or(kept)
    };
    Task::future(target).then(move |path| open_path(path, &display, opening_since, disk.clone()))
}

/// Shared logic for opening a path (from drop, dialog, or CLI argument).
///
/// A file opens at that file within its parent directory. A directory
/// opens at its first supported image. An archive opens at its first
/// image entry.
pub(crate) fn open_path(
    path: PathBuf,
    display: &crate::config::DisplayConfig,
    opening_since: Instant,
    disk: Option<crate::media::disk_thumbs::DiskThumbs>,
) -> Task<Message> {
    open_path_task(path, display, disk).map(move |message| match message {
        Message::Open(result) => Message::Open(OpenMessage::OpenCompleted {
            opening_since,
            result: Box::new(result),
        }),
        other => other,
    })
}

fn open_path_task(
    path: PathBuf,
    _display: &crate::config::DisplayConfig,
    disk: Option<crate::media::disk_thumbs::DiskThumbs>,
) -> Task<Message> {
    #[cfg(windows)]
    let prepare_sort = _display.explorer_sort;
    #[cfg(not(windows))]
    let prepare_sort = false;
    if archive::is_archive(&path) {
        return Task::perform(
            async move {
                let result = tokio::task::spawn_blocking({
                    let p = path.clone();
                    move || {
                        let index = Arc::new(ArchiveIndex::open(&p)?);
                        if let Some(disk) = disk {
                            let cleanup_index = index.clone();
                            tokio::task::spawn_blocking(move || {
                                disk.reconcile(
                                    &cleanup_index.archive_path,
                                    cleanup_index.image_names().map(Path::as_os_str),
                                );
                                crate::components::gallery::reconcile(
                                    &cleanup_index.archive_path,
                                    cleanup_index.image_names().map(Path::as_os_str),
                                );
                            });
                        }
                        Ok::<_, anyhow::Error>(index)
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
                (path, result)
            },
            |(path, result)| Message::Open(OpenMessage::ArchiveScanned(path, result)),
        );
    }

    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let (dir, start) = if path.is_dir() {
                    (path, None)
                } else {
                    if let Some(reason) = unsupported_file_message(&path) {
                        return (path, false, Err(reason));
                    }
                    let dir = path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_else(|| PathBuf::from("."));
                    (dir, Some(path))
                };

                let opened_dir = start.is_none();
                let watch = crate::app::folder_watch::FolderWatch::new(dir.clone());
                let result = if prepare_sort {
                    nav::scan_directory_unsorted(&dir)
                } else {
                    nav::scan_directory(&dir)
                };
                let name_sorted = !prepare_sort;
                match result {
                    Ok(files) => {
                        if let Some(disk) = disk {
                            reconcile_listing(disk, &Source::Fs, &files);
                        }
                        match start.or_else(|| files.first().cloned()) {
                            Some(start) => (
                                start,
                                opened_dir,
                                Ok(super::open::DirectoryListing {
                                    files,
                                    name_sorted,
                                    watch,
                                }),
                            ),
                            None => (
                                dir,
                                opened_dir,
                                Err(String::from("directory contains no supported images")),
                            ),
                        }
                    }
                    Err(e) => (start.unwrap_or(dir), opened_dir, Err(e.to_string())),
                }
            })
            .await
            .unwrap_or_else(|e| (PathBuf::new(), false, Err(e.to_string())))
        },
        |(path, opened_dir, result)| {
            Message::Open(OpenMessage::DirectoryScanned(path, opened_dir, result))
        },
    )
}

/// Reuse the opening scan for cache cleanup. Both the snapshot copy and cleanup
/// run on workers, so navigation keeps sole ownership of its mutable list.
fn reconcile_listing(
    disk: crate::media::disk_thumbs::DiskThumbs,
    source: &Source,
    files: &[PathBuf],
) {
    let Some(first) = files.first() else {
        return;
    };
    let (container, _) = crate::media::pipeline::cache_key(source, first);
    let live: Vec<_> = files
        .iter()
        .map(|path| match source {
            Source::Fs => path.file_name().unwrap_or_default().to_os_string(),
            Source::Archive(_) => path.as_os_str().to_os_string(),
        })
        .collect();
    tokio::task::spawn_blocking(move || {
        let live = || live.iter().map(|name| name.as_os_str());
        disk.reconcile(&container, live());
        crate::components::gallery::reconcile(&container, live());
    });
}

/// The per-move viewer reset shared by `scrub_to` and `complete_navigation`:
/// clear the pending move, stop any animation and video, drop the drag, and
/// reset pan, zoom (unless locked), file size, and rotation. The cursor set,
/// generation bump, cache prune, and exif clear differ between callers and stay
/// inline.
fn reset_for_move(viewer: &mut Viewer, zoom_mode: ZoomMode) {
    viewer.pending_nav = None;
    viewer.anim_player.stop();
    viewer.video.reset();
    viewer.drag = None;
    // Reset pan on navigation. Zoom is preserved only in LockZoomRatio mode.
    viewer.pan = (0.0, 0.0);
    if zoom_mode != ZoomMode::LockZoomRatio {
        viewer.manual_zoom = false;
    }
    viewer.current_file_size = None;
    viewer.rotation = 0;
}

/// Move the cursor (one step or to an absolute index), then update the
/// display from cache and fire loads. Never waits on anything.
pub(crate) fn navigate(win: &mut Window, shared: &mut Shared, target: NavTarget) -> Task<Message> {
    let pipeline = shared.pipeline.clone();
    let view = win.viewport_size;
    let window_id = win.id;
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };

    // Key navigation while a move is pending is dropped: the screen
    // advances at the rate blurs become available, never out of sync.
    // Absolute jumps (slider, filmstrip) replace the pending target
    // instead. Latest wins.
    if viewer.pending_nav.is_some() && matches!(target, NavTarget::Delta(_)) {
        return Task::none();
    }

    let len = viewer.nav.len();
    let cursor = viewer.nav.cursor();
    let target_index = match target {
        NavTarget::Delta(Direction::Forward) => (cursor + 1) % len,
        NavTarget::Delta(Direction::Backward) => (cursor + len - 1) % len,
        NavTarget::Index(index) => {
            let index = index % len;
            if index == cursor {
                viewer.abandon_pending_nav();
                return Task::none();
            }
            index
        }
    };
    let target_path = viewer.nav.files()[target_index].to_path_buf();

    // Something is on hand to show (full image, blur, or cached GIF):
    // move immediately.
    if viewer.displayable(&shared.thumbs, &target_path)
        || stand_in(shared, &viewer.source, &target_path).is_some()
    {
        return complete_navigation(win, shared, target_index, true);
    }

    // Nothing displayable yet. Hold position (current image stays on
    // screen, spinner appears after the grace period) and move the moment
    // the target has at least a blur.
    viewer.pending_nav = Some(target_index);
    viewer.pending_since = Some(Instant::now());

    let tasks = vec![
        fire_thumb(
            &pipeline,
            &mut shared.thumbs,
            viewer,
            target_path.clone(),
            ThumbUrgency::Urgent,
        ),
        fire_load(
            window_id,
            &mut shared.store,
            &pipeline,
            viewer,
            target_path,
            Tier::Full,
            view,
        ),
    ];
    Task::batch(tasks)
}

/// Move display, title, cursor, and filmstrip onto `index` with minimal side
/// effects (no generation bump, no prefetch, no probes, which run on settle).
/// The slider centers the cursor in the filmstrip. Key navigation (`center`
/// false) only scrolls enough to keep it on screen.
pub(crate) fn scrub_to(
    win: &mut Window,
    shared: &mut Shared,
    index: usize,
    center: bool,
) -> Task<Message> {
    let window_id = win.id;
    let zoom_mode = shared.config.standard.display.zoom_mode;
    let viewport = win.viewport_size;
    let window_w = win.strip_width();
    let show_filmstrip = shared.config.standard.chrome.filmstrip;
    let pipeline = shared.pipeline.clone();
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };

    viewer.nav.set_cursor(index);
    reset_for_move(viewer, zoom_mode);
    // Scrub clears exif eagerly; complete_navigation leaves it, relying on the
    // view's path filter to hide the stale panel. Behavior preserved as-is.
    viewer.exif = None;

    let current = viewer.nav.current().to_path_buf();
    let key = ImageKey::new(&viewer.source, &current);
    let resident = viewer
        .cache
        .get(&current)
        .is_some_and(|lease| lease.texture().is_some());
    if let Some(ram) = resident.then(|| shared.store.ram(&key)).flatten() {
        show_loaded(viewer, &current, ram.original_size, zoom_mode, viewport);
    } else {
        // Show the blur if one exists, otherwise a spinner. The sharp image
        // loads on settle.
        viewer.pending_since = Some(Instant::now());
        show_placeholder_or_clear(viewer, shared, &current, zoom_mode, viewport);
    }

    let mut tasks = Vec::new();
    if show_filmstrip {
        let cursor = viewer.nav.cursor();
        let len = viewer.nav.len();
        let offset = if center {
            crate::components::filmstrip::center_offset(cursor, window_w, len)
        } else {
            crate::components::filmstrip::keep_visible_offset(
                viewer.filmstrip_scroll_x,
                cursor,
                window_w,
                len,
            )
        };
        if offset != viewer.filmstrip_scroll_x {
            tasks.push(crate::components::filmstrip::scroll_strip(
                viewer, window_id, offset,
            ));
        }
    }
    // Follow the cursor with the outward fan.
    tasks.extend(fire_thumbnailer(
        &pipeline,
        &mut shared.thumbs,
        viewer,
        3,
        window_w,
        show_filmstrip,
    ));
    Task::batch(tasks)
}

/// A pending navigation's target just became displayable, finish the move.
pub(crate) fn resolve_pending_nav(win: &mut Window, shared: &mut Shared) -> Task<Message> {
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(target_index) = viewer.pending_nav else {
        return Task::none();
    };
    let Some(target_path) = viewer
        .nav
        .files()
        .get(target_index)
        .map(|p| p.to_path_buf())
    else {
        // The folder shrank while the move was pending (a file deleted outside
        // the app). The target is gone, so the move is abandoned.
        viewer.abandon_pending_nav();
        return Task::none();
    };
    if viewer.displayable(&shared.thumbs, &target_path)
        || stand_in(shared, &viewer.source, &target_path).is_some()
    {
        // No generation bump: the in-flight load for this very image must
        // survive the move (a bump would cancel it and double the decode).
        complete_navigation(win, shared, target_index, false)
    } else {
        Task::none()
    }
}

/// Move the cursor to `target_index`, which must have something
/// displayable, then update display, prefetch, caches, and filmstrip.
pub(crate) fn complete_navigation(
    win: &mut Window,
    shared: &mut Shared,
    target_index: usize,
    bump_generation: bool,
) -> Task<Message> {
    let window_id = win.id;
    let depth = shared.config.standard.browsing.prefetch_depth;
    let prefetch_vram = shared.config.advanced.resource.prefetch_vram;
    let zoom_mode = shared.config.standard.display.zoom_mode;
    let viewport = win.viewport_size;
    let window_w = win.strip_width();
    let show_filmstrip = shared.config.standard.chrome.filmstrip;
    let video_volume = shared.config.standard.video.volume;
    let video_muted = shared.config.standard.video.muted;
    let video_loop = shared.config.standard.video.looping;
    let hardware = shared.config.standard.video.hardware_decode;
    let pipeline = shared.pipeline.clone();
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };

    viewer.nav.set_cursor(target_index);

    if bump_generation {
        // Everything in flight for the old position is now stale, including
        // background thumbnails for the neighborhood left behind. Only this
        // window's own in-flight decodes cancel; other windows keep browsing.
        pipeline.bump_generation_for(window_id);
        pipeline.bump_thumb_generation();
        // Forget the queued thumbnails so the new neighborhood re-fires now
        // instead of waiting behind the stale queue. The stale tasks bail.
        viewer.in_flight_thumbs.clear();
    }

    reset_for_move(viewer, zoom_mode);

    // The animation decode cache prunes by window, the image cache by
    // byte budget.
    let keep = viewer.pinned_paths(depth);
    viewer.anim_player.prune_cache(&keep);

    let current = viewer.nav.current().to_path_buf();
    let mut tasks = vec![probe_size(viewer, current.clone())];

    if let Some(failure) = viewer.failed_loads.get(&current).cloned() {
        // Known-bad file: land on it showing the error, never re-decode.
        viewer.pending_since = None;
        viewer.displayed = DisplayedImage::Error(failure);
        viewer.displayed_path = Some(current.clone());
    } else if crate::video::is_video(&current) {
        // Video: blur-free spinner until the first frame arrives. The
        // session's tick subscription drives frames from here.
        viewer.pending_since = Some(Instant::now());
        show_placeholder_or_clear(viewer, shared, &current, zoom_mode, viewport);
        tasks.push(start_video(
            viewer,
            current.clone(),
            video_volume,
            video_muted,
            video_loop,
            hardware,
        ));
    } else if let Some(anim_task) = try_start_shared_anim(&mut shared.anim_store, viewer, &current)
    {
        // Animation resident in the shared store (this window or another): play it
        // with no decode. The blur stands in until frame 0 allocates.
        viewer.pending_since = Some(Instant::now());
        show_placeholder_or_clear(viewer, shared, &current, zoom_mode, viewport);
        tasks.push(anim_task.map(Message::Anim));
    } else {
        let key = ImageKey::new(&viewer.source, &current);
        // Take a lease: if a texture is resident anywhere (this window, or another
        // window holding the same file), share it at its current tier with no
        // upload. Otherwise request full, which decodes. An existing lease here is
        // left as-is.
        let store_tier = shared.store.tier(&key);
        let want = if store_tier >= Tier::View {
            store_tier
        } else {
            Tier::Full
        };
        tasks.push(fire_load(
            window_id,
            &mut shared.store,
            &pipeline,
            viewer,
            current.clone(),
            want,
            viewport,
        ));

        let resident = viewer
            .cache
            .get(&current)
            .and_then(|lease| lease.texture())
            .is_some();
        if let Some(ram) = resident.then(|| shared.store.ram(&key)).flatten() {
            // A texture is in hand (this window's, or shared from another window):
            // show it at once, the common case within the prefetch window.
            show_loaded(viewer, &current, ram.original_size, zoom_mode, viewport);
            // A view-res image promotes to full once navigation settles, debounced
            // by the displayed path so rapid pass-through never promotes.
            if store_tier < Tier::Full {
                let p = current.clone();
                tasks.push(Task::future(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    Message::Media(MediaMessage::PromoteCurrent(p))
                }));
            }
        } else {
            // RAM only here, or still decoding: the blur stands in while the store
            // brings it to a full-res texture (no disk read when the RAM survives).
            viewer.pending_since = Some(Instant::now());
            show_placeholder_or_clear(viewer, shared, &current, zoom_mode, viewport);
            if want < Tier::Full {
                tasks.push(fire_load(
                    window_id,
                    &mut shared.store,
                    &pipeline,
                    viewer,
                    current.clone(),
                    Tier::Full,
                    viewport,
                ));
            }
        }
    }

    // Leased-set only: keep the on-screen image and its prefetch window.
    // Everything else drops its lease, so the store demotes or evicts it.
    let pinned = viewer.pinned_paths(depth);
    viewer.cache.retain(|p, _| pinned.contains(p));

    if show_filmstrip {
        // Scroll only enough to keep the cursor on screen. Warm visible thumbs.
        let offset = crate::components::filmstrip::keep_visible_offset(
            viewer.filmstrip_scroll_x,
            viewer.nav.cursor(),
            window_w,
            viewer.nav.len(),
        );
        if offset != viewer.filmstrip_scroll_x {
            tasks.push(crate::components::filmstrip::scroll_strip(
                viewer, window_id, offset,
            ));
        }
    }

    pin_thumbs(&mut shared.thumbs, viewer, depth, window_w, show_filmstrip);

    // Re-aim the cursor fan. Thumbnail before prefetch: the thumbnailer skips
    // files already being full-loaded, so prefetch-first leaves no blur.
    tasks.extend(fire_thumbnailer(
        &pipeline,
        &mut shared.thumbs,
        viewer,
        3,
        window_w,
        show_filmstrip,
    ));
    tasks.extend(fire_prefetch(
        window_id,
        shared,
        viewer,
        depth,
        viewport,
        prefetch_vram,
    ));

    if shared.config.standard.chrome.info {
        tasks.push(fire_exif(win, shared));
    }

    Task::batch(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::viewing_app;

    #[tokio::test]
    async fn explicit_sort_reads_fresh_metadata_even_with_a_pending_scan() {
        use iced::futures::StreamExt;
        let dir = tempfile::tempdir().unwrap();
        let old = tempfile::tempdir().unwrap();
        let files = [dir.path().join("a.png"), dir.path().join("b.png")];
        let old_files = [old.path().join("a.png"), old.path().join("b.png")];
        for (path, size) in [
            (&files[0], 3),
            (&files[1], 2),
            (&old_files[0], 1),
            (&old_files[1], 2),
        ] {
            std::fs::write(path, vec![0; size]).unwrap();
        }
        let mut watch =
            crate::app::folder_watch::FolderWatch::new(dir.path().to_path_buf()).unwrap();
        // Give the test a cache the watcher doesn't know. macOS can still report
        // the new folder after the watch began, which clears the watcher's own.
        Arc::get_mut(&mut watch).unwrap().metadata = Default::default();
        for rescan_only in [true, false] {
            // Seed older values, which only a fresh read replaces.
            watch.metadata.read(old_files.to_vec(), true);
            let mut app = viewing_app(&["a.png", "b.png"], 0);
            app.shared.config.standard.display.sort_key = crate::config::SortKey::Size;
            let viewer = app.viewer_mut().unwrap();
            viewer.nav = Nav::new(files.to_vec(), &files[0]).unwrap();
            viewer.folder_watch = Some(watch.clone());
            viewer.scan_needed.set(true);
            let task = fire_refresh(&app.window, &app.shared, rescan_only);
            let mut stream = iced_runtime::task::into_stream(task).unwrap();
            let Some(iced_runtime::Action::Output(Message::Media(MediaMessage::SortCompleted {
                files: Some(ordered),
                ..
            }))) = stream.next().await
            else {
                panic!("expected sorted files")
            };
            assert_eq!(
                ordered,
                if rescan_only {
                    files.to_vec()
                } else {
                    vec![files[1].clone(), files[0].clone()]
                }
            );
        }
    }

    #[tokio::test]
    async fn sorting_a_large_known_listing_does_not_read_the_directory() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does-not-exist");
        let files: Vec<_> = (0..10_000)
            .rev()
            .map(|i| missing.join(format!("{i}.png")))
            .collect();
        let listed = refresh_listing(
            Some(files.clone()),
            missing.clone(),
            Arc::new(tokio::sync::Semaphore::new(1)),
        )
        .await
        .unwrap();
        assert_eq!(listed, files);
        let (ordered, active) = resolve_sort(
            listed,
            Source::Fs,
            Default::default(),
            None,
            None,
            #[cfg(windows)]
            ExplorerQuery::default(),
        )
        .await
        .unwrap();
        assert_eq!(ordered.len(), 10_000);
        assert_eq!(ordered[0], missing.join("0.png"));
        assert!(!active);
    }

    #[tokio::test]
    async fn filesystem_refresh_reads_changes_and_distinguishes_failure_from_empty() {
        let temp = tempfile::tempdir().unwrap();
        let gate = Arc::new(tokio::sync::Semaphore::new(1));
        let file = temp.path().join("added.png");
        std::fs::write(&file, []).unwrap();
        assert_eq!(
            refresh_listing(None, temp.path().into(), gate.clone())
                .await
                .unwrap(),
            vec![file.clone()]
        );
        std::fs::remove_file(file).unwrap();
        assert_eq!(
            refresh_listing(None, temp.path().into(), gate.clone()).await,
            Some(vec![])
        );
        assert!(
            refresh_listing(None, temp.path().join("absent"), gate)
                .await
                .is_none()
        );
    }

    #[test]
    fn settings_changes_do_not_drop_a_pending_filesystem_scan() {
        let mut app = viewing_app(&["folder/a.png"], 0);
        let _ = fire_resort(&app.window, &app.shared);
        let _ = super::super::open::update(
            &mut app.window,
            &mut app.shared,
            OpenMessage::DirectoryChanged("folder".into()),
        );
        app.shared.config.standard.display.sort_desc = true;
        let _ = fire_resort(&app.window, &app.shared);
        assert!(app.viewer().unwrap().scan_needed.get());
        assert!(!app.viewer().unwrap().rescan_only.get());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn disabling_explorer_cancels_the_old_wait_and_starts_manual_sort() {
        let mut app = viewing_app(&["a.png"], 0);
        app.shared.config.standard.display.explorer_sort = true;
        let _ = fire_resort(&app.window, &app.shared);
        let old_request = app.viewer().unwrap().sort_request.get();
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        *app.viewer().unwrap().sort_cancel.borrow_mut() = Some(cancel);
        app.shared.config.standard.display.explorer_sort = false;
        let _ = fire_resort(&app.window, &app.shared);
        assert!(cancelled.await.is_ok());
        let viewer = app.viewer().unwrap();
        assert_ne!(viewer.sort_request.get(), old_request);
        assert!(!viewer.sort_again.get());
        assert!(
            !viewer
                .sort_settings
                .borrow()
                .as_ref()
                .unwrap()
                .explorer_sort
        );
    }

    #[test]
    fn supported_files_have_no_unsupported_message() {
        assert!(unsupported_file_message(Path::new("a.png")).is_none());
        assert!(unsupported_file_message(Path::new("PHOTO.PNG")).is_none());
    }

    #[test]
    fn unsupported_files_report_their_type() {
        let msg = unsupported_file_message(Path::new("notes.txt")).unwrap();
        assert!(msg.contains("unsupported"));
        assert!(msg.contains("txt"));
        assert_eq!(
            unsupported_file_message(Path::new("READ.TXT")).as_deref(),
            Some("unsupported file type (.txt)")
        );
    }

    #[test]
    fn extensionless_files_are_unsupported() {
        assert!(unsupported_file_message(Path::new("LICENSE")).is_some());
    }

    #[test]
    fn a_step_is_dropped_while_a_move_is_pending() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = navigate(
            &mut app.window,
            &mut app.shared,
            NavTarget::Delta(Direction::Forward),
        );
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 0); // never moved
        assert_eq!(v.pending_nav, Some(1)); // pending target untouched
    }

    #[test]
    fn a_pending_move_survives_the_folder_shrinking() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(2);
        // Two files vanish out from under the pending move (an external
        // delete plus rescan).
        app.viewer_mut()
            .unwrap()
            .nav
            .replace_files(vec!["a.png".into()]);
        let _ = resolve_pending_nav(&mut app.window, &mut app.shared);
        let v = app.viewer().unwrap();
        assert!(v.pending_nav.is_none());
        assert_eq!(v.nav.cursor(), 0);
    }

    #[test]
    fn opening_deep_fans_thumbnails_from_the_cursor() {
        let names: Vec<String> = (0..200).map(|i| format!("{i:04}.png")).collect();
        let files: Vec<std::path::PathBuf> = names.iter().map(std::path::PathBuf::from).collect();
        let start = files[100].clone();
        let nav = crate::nav::Nav::new(files, &start).unwrap();
        let mut app = crate::app::test_support::empty_app();
        app.shared.config.standard.chrome.filmstrip = true;
        let _ = open_viewer(
            &mut app.window,
            &mut app.shared,
            nav,
            crate::media::pipeline::Source::Fs,
            false,
            None,
            None,
        );
        let v = app.viewer().unwrap();
        // Queued thumbnails cluster on the cursor (100), never stranded at 0.
        assert!(!v.in_flight_thumbs.is_empty());
        assert!(v.in_flight_thumbs.iter().all(|p| {
            let n: usize = p.file_stem().unwrap().to_str().unwrap().parse().unwrap();
            (90..=110).contains(&n)
        }));
    }

    #[test]
    fn opening_a_window_on_a_shared_gif_reuses_the_frames() {
        use crate::media::animation::{AnimatedImage, RawFrame};
        use crate::media::pipeline::Source;
        use crate::media::store::{AnimRam, ImageKey, Tier};
        use std::sync::Arc;

        let mut app = crate::app::test_support::empty_app();
        let path = std::path::Path::new("a.gif");
        let key = ImageKey::new(&Source::Fs, path);
        // Another window's decode left the frames resident in the shared
        // store. The lease stands in for that window's demand.
        let (_lease, _) =
            app.shared
                .anim_store
                .request(key.clone(), path.to_path_buf(), Source::Fs, Tier::InRam);
        app.shared.anim_store.on_decoded(
            key,
            AnimRam {
                frames: Arc::new(AnimatedImage {
                    width: 2,
                    height: 2,
                    frames: vec![RawFrame {
                        left: 0,
                        top: 0,
                        width: 2,
                        height: 2,
                        pixels: vec![0u8; 16],
                        dispose: gif::DisposalMethod::Keep,
                        delay: std::time::Duration::from_millis(100),
                    }],
                    thumbnail: None,
                }),
                decode_time: None,
            },
        );

        let nav = crate::nav::Nav::new(vec![path.to_path_buf()], path).unwrap();
        let _ = open_viewer(
            &mut app.window,
            &mut app.shared,
            nav,
            Source::Fs,
            false,
            None,
            None,
        );

        // The fresh window plays the shared frames instead of re-decoding
        // the file through the still store.
        let v = app.viewer().unwrap();
        assert!(v.anim_player.has_cached(path));
        assert!(!v.in_flight.contains(path));
    }

    #[test]
    fn navigating_blurs_neighbors_even_while_prefetching_them() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png", "d.png"], 0);
        let _ = complete_navigation(&mut app.window, &mut app.shared, 0, true);
        let v = app.viewer().unwrap();
        // The next image is queued for a blur, not only a full prefetch load.
        assert!(v.in_flight_thumbs.contains(std::path::Path::new("b.png")));
        assert!(v.in_flight.contains(std::path::Path::new("b.png")));
    }

    #[test]
    fn an_absolute_jump_replaces_a_pending_target() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = navigate(&mut app.window, &mut app.shared, NavTarget::Index(2));
        // c.png isn't cached, so the pending target moves to it (latest wins).
        assert_eq!(app.viewer().unwrap().pending_nav, Some(2));
    }

    #[test]
    fn jumping_to_the_current_index_clears_the_pending_move() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = navigate(&mut app.window, &mut app.shared, NavTarget::Index(0));
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 0);
        assert!(v.pending_nav.is_none());
    }

    #[test]
    fn a_cache_miss_holds_position_and_defers_the_move() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = navigate(
            &mut app.window,
            &mut app.shared,
            NavTarget::Delta(Direction::Forward),
        );
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 0); // stays put, screen never goes empty
        assert_eq!(v.pending_nav, Some(1));
    }

    #[test]
    fn resolve_pending_waits_until_the_target_is_displayable() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = resolve_pending_nav(&mut app.window, &mut app.shared);
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 0);
        assert_eq!(v.pending_nav, Some(1)); // still nothing to show
    }

    #[test]
    fn a_step_moves_at_once_when_the_target_has_a_blur() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        crate::app::test_support::cache_thumb(&mut app, "b.png", 4, 4);
        let _ = navigate(
            &mut app.window,
            &mut app.shared,
            NavTarget::Delta(Direction::Forward),
        );
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 1); // b.png had a thumb, so the cursor moved
        assert!(v.pending_nav.is_none());
    }

    #[test]
    fn resolve_pending_completes_once_a_blur_arrives() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        crate::app::test_support::cache_thumb(&mut app, "b.png", 4, 4);
        let _ = resolve_pending_nav(&mut app.window, &mut app.shared);
        let v = app.viewer().unwrap();
        assert_eq!(v.nav.cursor(), 1);
        assert!(v.pending_nav.is_none());
    }

    #[test]
    fn scrubbing_centers_the_cursor_in_the_filmstrip() {
        let names: Vec<String> = (0..100).map(|i| format!("{i:03}.png")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, 0);
        app.shared.config.standard.chrome.filmstrip = true;
        assert_eq!(app.viewer().unwrap().filmstrip_scroll_x, 0.0);
        // Scrubbing the slider (center = true) centers the cursor.
        let _ = scrub_to(&mut app.window, &mut app.shared, 50, true);
        let expected = crate::components::filmstrip::center_offset(50, 800.0, 100);
        assert_eq!(app.viewer().unwrap().filmstrip_scroll_x, expected);
        assert!(expected > 0.0);
    }

    fn many() -> Vec<String> {
        (0..100).map(|i| format!("{i:03}.png")).collect()
    }

    #[test]
    fn a_jump_drops_stale_far_in_flight_thumbnails() {
        let names = many();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, 0);
        // A thumbnail queued far from the jump target.
        app.viewer_mut()
            .unwrap()
            .in_flight_thumbs
            .insert("005.png".into());
        let _ = complete_navigation(&mut app.window, &mut app.shared, 90, true);
        // The far, stale entry is abandoned. Only the new neighborhood re-fires.
        assert!(
            !app.viewer()
                .unwrap()
                .in_flight_thumbs
                .contains(std::path::Path::new("005.png"))
        );
    }

    #[test]
    fn a_pending_resolve_keeps_far_in_flight_thumbnails() {
        let names = many();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, 0);
        app.viewer_mut()
            .unwrap()
            .in_flight_thumbs
            .insert("005.png".into());
        // Resolving a pending move (no bump) preserves the in-flight load.
        let _ = complete_navigation(&mut app.window, &mut app.shared, 90, false);
        assert!(
            app.viewer()
                .unwrap()
                .in_flight_thumbs
                .contains(std::path::Path::new("005.png"))
        );
    }
}
