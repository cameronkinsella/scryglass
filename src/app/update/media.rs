use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::i18n::fl;
use crate::media::MediaError;
use crate::media::animation::AnimatedImage;
use crate::media::cache::ImageCache;
use crate::media::pipeline::{Source, ThumbUrgency, thumb_key};
use crate::media::store::{AnimRam, ImageKey, RamImage, Tier};
use crate::ui::image_surface::Keepalive;

use crate::app::state::{LoadFailure, Session, Thumb, Viewer};

/// How one tile production ended.
#[derive(Debug, Clone)]
pub enum TileOutcome {
    /// Uploaded and ready to install.
    Ready(Keepalive),
    /// Bailed before the resample: the view moved to another level.
    Canceled,
    /// The resample or upload failed. The next demand pass retries.
    Failed,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// A still decoded to RAM, from a store decode job. Install it in the store
    /// (which mints the texture next) and show it if it is the on-screen image.
    /// The RAM source is boxed to keep this routing message small.
    Decoded {
        key: ImageKey,
        path: PathBuf,
        ram: Box<RamImage>,
        thumb: Option<Thumb>,
    },
    /// A store upload finished: install the texture at its tier and swap the
    /// shared cell. Every window leasing this image sees it sharpen.
    TextureReady {
        key: ImageKey,
        tier: Tier,
        texture: Keepalive,
    },
    /// A tile production finished: install it in the resident pyramid, or
    /// release its claim. `pyramid` is the pyramid it was cut for, so a
    /// production outliving a re-mint never installs into the wrong grid.
    TileReady {
        key: ImageKey,
        tile: crate::media::tiles::TileKey,
        outcome: TileOutcome,
        pyramid: Keepalive,
    },
    /// A zoom gesture's settle timer fired: run the tile demand pass if no
    /// later zoom change superseded it.
    TilesSettled {
        epoch: u64,
    },
    /// An exact-scale tile finished: install it in the pyramid's exact
    /// layer for `target`, or release its claim on `None`.
    ExactReady {
        key: ImageKey,
        target: (u32, u32),
        tile: crate::media::tiles::TileKey,
        texture: Option<Keepalive>,
        pyramid: Keepalive,
    },
    /// An upload could not reach the GPU after retries. Clear the pending mark so
    /// a later pass can try again.
    MintFailed {
        key: ImageKey,
    },
    /// A store decode produced no still: cancelled by a newer navigation, a real
    /// decode failure, or a file that vanished.
    DecodeFailed {
        key: ImageKey,
        path: PathBuf,
        err: MediaError,
    },
    /// A store decode turned out to be an animation. The still store forgets the
    /// key. The frames are registered in the shared animation store instead, where
    /// other windows share them. `decode_time` feeds that store's dynamic evict.
    AnimDecoded {
        key: ImageKey,
        path: PathBuf,
        anim: Arc<AnimatedImage>,
        decode_time: Duration,
        thumb: Option<Thumb>,
    },
    ThumbLoaded {
        source: Source,
        path: PathBuf,
        urgency: ThumbUrgency,
        /// It replaces one whose file changed.
        renews: bool,
        result: Result<Thumb, MediaError>,
    },
    /// A thumbnail too far away to keep in memory is on disk, or failed.
    ThumbPrepared {
        source: Source,
        path: PathBuf,
        result: Result<(), MediaError>,
    },
    FileSizeProbed(PathBuf, u64),
    ExifLoaded(PathBuf, Vec<(exif::Tag, String)>),
    /// Debounced after navigation settles on a view-res neighbor: promote its
    /// lease to a full-res texture so zoom is crisp, unless navigation moved on.
    PromoteCurrent(PathBuf),
    Resorted(Vec<PathBuf>),
    /// A sort result tagged with its request so superseded work is ignored.
    SortCompleted {
        files: Option<Vec<PathBuf>>,
        request: u64,
        revision: u64,
        explorer_active: bool,
    },
    /// Files in the open folder were just written, maybe not completely yet.
    FilesChanged(Changes),
    /// The folder went quiet after changes to these files.
    FilesSettled(Changes),
}
use iced::Task;

use crate::anim::AnimMessage;
use crate::app::folder_watch::Changes;
use crate::app::state::DisplayedImage;
use crate::app::update::media_tasks::fire_thumb;
use crate::app::update::{
    complete_navigation, fire_thumbnailer, refresh, refresh_thumbs, resolve_pending_nav, run_jobs,
    run_jobs_at, show_loaded, show_placeholder_or_clear,
};
use crate::app::viewer_math::compute_zoom;
use crate::app::{Message as AppMessage, Shared, Window};
use crate::components::filmstrip;
use crate::config::ZoomMode;
use crate::media::pipeline::Lane;
use crate::ui::geometry::turned_size;

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::Decoded {
            key,
            path,
            ram,
            thumb,
        } => {
            let zoom_mode = shared.config.standard.display.zoom_mode;
            let viewport = win.viewport_size;
            let pipeline = shared.pipeline.clone();
            let original_size = ram.original_size;
            let turnable = fits_one_texture(&ram);
            let mut zoom = None;
            // Install the RAM source. The store answers with the upload job that
            // mints the texture at the tier this image is wanted.
            let outcome = shared.store.on_decoded(key.clone(), *ram);
            let stale = shared.store.is_stale(&key);
            if let Some(viewer) = win.viewer_mut() {
                viewer.in_flight.remove(&path);
                store_decoded_thumb(viewer, &mut shared.thumbs, &path, thumb, stale);
                // Put it on screen now. The texture lands shortly via
                // TextureReady, and the blur stands in until it does.
                if viewer.has_resident_texture(&path) || viewer.anim_player.has_cached(&path) {
                    // Except a changed file: its old version stays up until
                    // then. An unfocused window draws a copy made for its zoom,
                    // so the new one is made for the same zoom.
                    let size = turned_size(original_size, viewer.rotation);
                    if viewer.nav.current() == path
                        && viewer.displayed.original_size() == Some(size)
                    {
                        zoom = Some(viewer.zoom);
                    }
                } else if viewer.nav.current() == path {
                    if !turnable {
                        // A larger file took this one's place, and tiles never turn.
                        viewer.rotation = 0;
                    }
                    show_loaded(viewer, &path, original_size, zoom_mode, viewport);
                }
            }
            let upload = run_jobs_at(
                win.id,
                outcome.jobs,
                &pipeline,
                Lane::Current,
                viewport,
                zoom,
            );
            Task::batch([upload, resolve_pending_nav(win, shared)])
        }

        Message::TextureReady { key, tier, texture } => {
            let viewport = win.viewport_size;
            let pipeline = shared.pipeline.clone();
            let tiled = texture.tiles().is_some();
            // Swap the shared cell. Every window leasing this image now draws it.
            let outcome = shared.store.on_minted(key.clone(), tier, texture);
            promote_if_waiting(win, shared, &key);
            let jobs = run_jobs(win.id, outcome.jobs, &pipeline, Lane::Current, viewport);
            if tiled {
                // A freshly minted pyramid is empty: fill its visible set now.
                return Task::batch([jobs, super::media_tasks::fire_tiles(win, shared)]);
            }
            jobs
        }

        Message::MintFailed { key } => {
            let viewport = win.viewport_size;
            let pipeline = shared.pipeline.clone();
            let outcome = shared.store.on_mint_failed(&key);
            run_jobs(win.id, outcome.jobs, &pipeline, Lane::Current, viewport)
        }

        Message::TileReady {
            key,
            tile,
            outcome,
            pyramid,
        } => {
            // Install into the shared pyramid, unless it was re-minted while
            // this production flew (a tile cut for another grid would draw
            // misaligned). Every window leasing the image sees the tile on
            // its next frame.
            if let Some(resident) = shared.store.shared(&key)
                && std::sync::Arc::ptr_eq(&resident, &pyramid)
                && let Some(tiles) = resident.tiles()
            {
                tiles.settle(tile);
                match outcome {
                    TileOutcome::Ready(texture) => tiles.insert(tile, texture),
                    // Re-request a canceled tile some view still wants. The
                    // level guard stops cross-window ping-pong.
                    TileOutcome::Canceled if tiles.wants_lod(tile.lod) => {
                        return super::media_tasks::fire_tiles(win, shared);
                    }
                    TileOutcome::Canceled => {}
                    // A failed production schedules its own paced retry: an
                    // unchanged view runs no ambient demand passes, so
                    // nothing else would re-request the tile on a resting
                    // view. The epoch guard drops it if the view moves on.
                    TileOutcome::Failed => {
                        let epoch = win.tile_epoch;
                        return Task::future(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            AppMessage::Media(Message::TilesSettled { epoch })
                        });
                    }
                }
            }
            Task::none()
        }

        Message::TilesSettled { epoch } => {
            if win.tile_epoch == epoch {
                super::media_tasks::fire_tiles(win, shared)
            } else {
                Task::none()
            }
        }

        Message::ExactReady {
            key,
            target,
            tile,
            texture,
            pyramid,
        } => {
            if let Some(resident) = shared.store.shared(&key)
                && std::sync::Arc::ptr_eq(&resident, &pyramid)
                && let Some(tiles) = resident.tiles()
            {
                let failed = texture.is_none();
                tiles.settle_exact(target, tile, texture);
                if exact_retry_wanted(tiles, target, failed) {
                    let epoch = win.tile_epoch;
                    return Task::future(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        AppMessage::Media(Message::TilesSettled { epoch })
                    });
                }
            }
            Task::none()
        }

        Message::AnimDecoded {
            key,
            path,
            anim,
            decode_time,
            thumb,
        } => {
            // Not a still: the still store forgets it, and the leftover still lease drops.
            let stale = shared.store.is_stale(&key);
            shared.store.abandon(&key);
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            viewer.in_flight.remove(&path);
            store_decoded_thumb(viewer, &mut shared.thumbs, &path, thumb, stale);
            viewer.cache.remove(&path);
            let dims = (anim.width, anim.height);
            let play = register_animation(
                viewer,
                &mut shared.anim_store,
                key,
                &path,
                AnimRam {
                    frames: anim,
                    decode_time: Some(decode_time),
                },
            );
            // A canvas past the device texture limit decodes fine but no
            // frame can ever upload. Say so instead of leaving the thumbnail
            // with no explanation.
            let too_large = crate::ui::image_surface::max_texture_dim()
                .is_some_and(|max| dims.0 > max || dims.1 > max);
            let toast = if too_large {
                crate::app::update::push_toast(
                    win,
                    shared,
                    crate::components::toasts::ToastKind::Error,
                    fl!(
                        "animation-too-large",
                        width = dims.0.to_string(),
                        height = dims.1.to_string()
                    ),
                )
            } else {
                Task::none()
            };
            let again = if stale {
                refresh::files_changed(win, shared, [path])
            } else {
                Task::none()
            };
            Task::batch([play, toast, again, resolve_pending_nav(win, shared)])
        }

        Message::DecodeFailed { key, path, err } => {
            let viewport = win.viewport_size;
            let pipeline = shared.pipeline.clone();
            // Cancelled by a newer navigation: retry it if a holder still wants
            // it. A real failure or an animation: forget it.
            let cancelled = matches!(err, MediaError::Cancelled);
            let outcome = shared.store.on_decode_failed(&key, cancelled);
            let gave_up = cancelled && outcome.jobs.is_empty();
            let retry_jobs = run_jobs(win.id, outcome.jobs, &pipeline, Lane::Current, viewport);

            let Some(viewer) = win.viewer_mut() else {
                return retry_jobs;
            };
            viewer.in_flight.remove(&path);
            viewer.in_flight_thumbs.remove(&path);
            if gave_up && shared.thumbs.is_outdated(&thumb_key(&viewer.source, &path)) {
                // The queue left the thumbnail to this decode.
                return refresh_thumbs(win, shared);
            }
            // A changed file that cannot be read yet is no error either: it is
            // tried again later, and any old version stays until then.
            let kept = viewer
                .cache
                .get(&path)
                .is_some_and(|lease| shared.store.tracks(lease))
                || viewer.anim_player.has_cached(&path);
            if cancelled || kept {
                return retry_jobs;
            }

            let pending = viewer
                .pending_nav
                .and_then(|i| viewer.nav.files().get(i).map(|p| (i, p.to_path_buf())));
            if viewer.pending_nav.is_some() && pending.is_none() {
                // The folder shrank while the move was pending: the target is
                // gone and the move can never resolve.
                viewer.pending_nav = None;
            }
            let is_current = viewer.nav.current() == path;
            let is_pending = pending.as_ref().is_some_and(|(_, target)| *target == *path);
            if !is_current && !is_pending {
                return retry_jobs;
            }
            viewer.pending_since = None;
            if is_pending {
                viewer.pending_nav = None;
            }
            // The file vanished (deleted outside the app): drop it and move on
            // instead of erroring. The watcher usually removes it first. Only
            // filesystem sources qualify: an archive entry's nav path is a name
            // inside the archive, never a file on disk, so a failing entry must
            // become an error stop below instead of silently leaving the list.
            if viewer.is_fs() && !path.exists() {
                viewer.cache.remove(&path);
                shared.thumbs.remove(&thumb_key(&viewer.source, &path));
                viewer.anim_player.remove(&path);
                viewer.failed_thumbs.remove(&path);
                viewer.prepared_thumbs.remove(&path);
                viewer.failed_loads.remove(&path);
                if !viewer.nav.remove(&path) {
                    win.session = Session::Empty;
                    return retry_jobs;
                }
                let cursor = viewer.nav.cursor();
                return Task::batch([retry_jobs, complete_navigation(win, shared, cursor, true)]);
            }
            // The file exists but won't decode (a video renamed to .png, a
            // truncated image). Remember it and show the error in place.
            let failure = LoadFailure::new(&path, err);
            viewer.failed_loads.insert(path.clone(), failure.clone());

            if is_pending && let Some((index, _)) = pending {
                return Task::batch([retry_jobs, complete_navigation(win, shared, index, false)]);
            }
            // The current file failed in place: show the error unless a good
            // image for it is already on screen.
            let already_shown = matches!(viewer.displayed, DisplayedImage::Full { .. })
                && viewer.displayed_path.as_deref() == Some(&*path);
            if !already_shown {
                viewer.displayed = DisplayedImage::Error(failure);
                viewer.displayed_path = Some(path.clone());
            }
            retry_jobs
        }

        Message::ThumbLoaded {
            source,
            path,
            urgency,
            renews,
            result,
        } => {
            let zoom_mode = shared.config.standard.display.zoom_mode;
            let viewport = win.viewport_size;
            let window_w = win.strip_width();
            let show_filmstrip = shared.config.standard.chrome.filmstrip;
            let pipeline = shared.pipeline.clone();
            // Another archive can hold the same entry names.
            let viewer = win.viewer_mut().filter(|v| v.source.is_same(&source));
            if renews && (viewer.is_none() || result.is_err()) {
                shared.thumbs.mark_outdated(thumb_key(&source, &path));
            }
            let Some(viewer) = viewer else {
                return Task::none();
            };

            match result {
                Ok(thumb) => {
                    viewer.in_flight_thumbs.remove(&path);
                    let cost = thumb.byte_cost();
                    shared
                        .thumbs
                        .insert(thumb_key(&viewer.source, &path), thumb, cost);
                    if viewer.nav.current() == path
                        && viewer.pending_since.is_some()
                        && viewer.pending_nav.is_none()
                    {
                        show_placeholder_or_clear(viewer, shared, &path, zoom_mode, viewport);
                    }
                }
                // Cancelled. While a full decode of this file is in flight the
                // slot stays parked for it (cheap-only probes bail this way by
                // design) and the decode's completion releases it. Otherwise
                // the cancel came from a generation bump, possibly another
                // window's, which never clears this window's set: release the
                // slot so the pump can re-queue the path instead of skipping
                // it forever. A duplicate job after a same-window re-fire is
                // bounded waste, a wedged slot is not.
                Err(MediaError::Cancelled) => {
                    if !viewer.in_flight.contains(&path) {
                        viewer.in_flight_thumbs.remove(&path);
                    }
                    if renews {
                        // The walk took it for done while it was being renewed.
                        viewer.restart_thumb_scan();
                    }
                }
                Err(_) => {
                    viewer.in_flight_thumbs.remove(&path);
                    if urgency == ThumbUrgency::Background {
                        viewer.failed_thumbs.insert(path.clone());
                    }
                }
            }

            let mut tasks = fire_thumbnailer(
                &pipeline,
                &mut shared.thumbs,
                viewer,
                1,
                window_w,
                show_filmstrip,
            );
            tasks.push(resolve_pending_nav(win, shared));
            Task::batch(tasks)
        }

        Message::ThumbPrepared {
            source,
            path,
            result,
        } => {
            let window_w = win.strip_width();
            let show_filmstrip = shared.config.standard.chrome.filmstrip;
            let pipeline = shared.pipeline.clone();
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            // Another archive can hold the same entry names.
            if !viewer.source.is_same(&source) {
                return Task::none();
            }
            viewer.in_flight_thumbs.remove(&path);
            match result {
                Ok(()) => {
                    viewer.prepared_thumbs.insert(path.clone());
                }
                Err(MediaError::Cancelled) => {}
                Err(_) => {
                    viewer.failed_thumbs.insert(path.clone());
                }
            }
            let mut tasks = Vec::new();
            let target = viewer.pending_nav.and_then(|i| viewer.nav.files().get(i));
            if target == Some(&path) {
                // The jump found this file's slot taken and still needs a blur.
                let urgency = ThumbUrgency::Urgent;
                tasks.push(fire_thumb(
                    &pipeline,
                    &mut shared.thumbs,
                    viewer,
                    path,
                    urgency,
                ));
            }
            tasks.extend(fire_thumbnailer(
                &pipeline,
                &mut shared.thumbs,
                viewer,
                1,
                window_w,
                show_filmstrip,
            ));
            Task::batch(tasks)
        }

        Message::FileSizeProbed(path, size) => {
            if let Some(viewer) = win.viewer_mut()
                && viewer.nav.current() == path
            {
                viewer.current_file_size = Some(size);
            }
            Task::none()
        }

        Message::FilesChanged(changes) => {
            let paths = refresh::affected(win, shared, changes);
            refresh::files_changed(win, shared, paths)
        }
        Message::FilesSettled(changes) => {
            let lost = changes.lost;
            let paths = refresh::affected(win, shared, changes);
            refresh::files_settled(win, shared, &paths, lost)
        }

        Message::SortCompleted {
            files,
            request,
            revision,
            explorer_active,
        } => {
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            if viewer.sort_request.get() != request {
                return Task::none();
            }
            viewer.sort_in_flight.set(false);
            let again = viewer.sort_again.replace(false);
            let rescan_only = viewer.rescan_only.get();
            if viewer.nav.revision() != revision {
                return super::navigation::fire_refresh(win, shared, rescan_only);
            }
            viewer.sort_cancel.borrow_mut().take();
            let Some(files) = files else {
                return if again {
                    super::navigation::fire_refresh(win, shared, rescan_only)
                } else {
                    Task::none()
                };
            };
            // A request that arrived mid-run may stand for a newer change, so
            // its scan stays due.
            if !again && viewer.scan_needed.replace(false) {
                // A filesystem refresh may include repaired files. Merely
                // reordering the same files must preserve cached decode errors.
                viewer.failed_loads.clear();
            }
            viewer.explorer_sort_active = explorer_active;
            let applied = if rescan_only {
                let dir = viewer
                    .nav
                    .current()
                    .parent()
                    .unwrap_or(std::path::Path::new("."))
                    .to_path_buf();
                super::open::update(
                    win,
                    shared,
                    crate::app::OpenMessage::DirectoryRescanned(dir, Some(files)),
                )
            } else {
                update(win, shared, Message::Resorted(files))
            };
            if !again {
                return applied;
            }
            // Show this result before running the trailing refresh. Discarding
            // it would leave a folder that keeps changing stuck on an old list.
            Task::batch([
                applied,
                super::navigation::fire_refresh(win, shared, rescan_only),
            ])
        }
        Message::Resorted(files) => {
            let window_id = win.id;
            let window_w = win.strip_width();
            let show_filmstrip = shared.config.standard.chrome.filmstrip;
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            // Focus/menu refreshes often detect the order we already have.
            // Keep the user's scroll position and thumbnail work in that case.
            // A container's initial sort must still select its first file.
            if files.is_empty() {
                if matches!(viewer.source, crate::media::pipeline::Source::Fs) {
                    win.session = crate::app::state::Session::Empty;
                }
                return Task::none();
            }
            if files == viewer.nav.files() && !viewer.resort_to_first {
                return Task::none();
            }
            let previous = viewer.nav.current().to_path_buf();
            replace_files_keeping_pending(viewer, files);

            if viewer.resort_to_first {
                // More favorites can still be found.
                viewer.resort_to_first = viewer.favorites.is_some();
                if viewer.nav.cursor() != 0 {
                    return complete_navigation(win, shared, 0, true);
                }
            }

            if viewer.nav.current() != previous {
                let cursor = viewer.nav.cursor();
                return complete_navigation(win, shared, cursor, true);
            }
            let mut tasks = Vec::new();
            if show_filmstrip {
                // A resort reshuffles the whole strip, so recenter the cursor
                // like a fresh open.
                let offset =
                    filmstrip::open_offset(viewer.nav.cursor(), window_w, viewer.nav.len());
                tasks.push(filmstrip::scroll_strip(viewer, window_id, offset));
                tasks.push(refresh_thumbs(win, shared));
            }
            Task::batch(tasks)
        }

        Message::PromoteCurrent(path) => {
            let viewport = win.viewport_size;
            let window = win.id;
            let pipeline = shared.pipeline.clone();
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            // Only promote if navigation is still resting on this image, so a
            // quick pass-through never re-uploads it at full resolution.
            if viewer.displayed_path.as_deref() != Some(&*path) {
                return Task::none();
            }
            // Raise the on-screen image's lease to a full-res texture for crisp
            // zoom. The store re-uploads from the RAM it already holds, and the
            // renewal unparks an entry whose upload failed.
            let Some(lease) = viewer.cache.get(&path) else {
                return Task::none();
            };
            let outcome = shared.store.renew(lease, Tier::Full);
            run_jobs(window, outcome.jobs, &pipeline, Lane::Current, viewport)
        }

        Message::ExifLoaded(path, fields) => {
            if let Some(viewer) = win.viewer_mut()
                && viewer.nav.current() == path
            {
                viewer.exif = Some((path, fields));
            }
            Task::none()
        }
    }
}

/// Keep the thumbnail a decode of `path` brought along. It counts as outdated
/// still if the file changed again meanwhile (`stale`), or if a thumbnail job
/// that may have read an older version is yet to land.
fn store_decoded_thumb(
    viewer: &mut Viewer,
    thumbs: &mut ImageCache<Thumb>,
    path: &std::path::Path,
    thumb: Option<Thumb>,
    stale: bool,
) {
    // Release the thumb slot too: a cheap-only probe parked it for this decode
    // to fill (fire_thumb), and nothing else clears it.
    let loading = viewer.in_flight_thumbs.remove(path);
    let Some(thumb) = thumb else {
        return;
    };
    let key = thumb_key(&viewer.source, path);
    if !stale && !loading {
        thumbs.take_outdated(&key);
    }
    let cost = thumb.byte_cost();
    thumbs.insert(key, thumb, cost);
}

/// Whether a finished exact production should schedule the paced retry: it
/// failed, and its target layer is still resident. A resting view runs no
/// ambient demand passes, so nothing else would re-request the tile. An
/// evicted target's productions bail rather than fail, so they never retry.
fn exact_retry_wanted(
    tiles: &crate::ui::image_surface::TileSet,
    target: (u32, u32),
    failed: bool,
) -> bool {
    failed && tiles.exact_serves(target)
}

/// If this window's view is still standing in with its blur (or nothing at
/// all, or an older version of the file) for exactly the image behind `key`,
/// promote it to the full display now that a texture exists. This covers the
/// image that became resident via a shared upload (another window's decode),
/// so no decode of this window's own ever fired show_loaded. The store answers
/// one window's upload job, and the router sweeps every other window through
/// here on its completion.
pub(crate) fn promote_if_waiting(win: &mut Window, shared: &Shared, key: &ImageKey) {
    let viewport = win.viewport_size;
    let zoom_mode = shared.config.standard.display.zoom_mode;
    let Some(viewer) = win.viewer_mut() else {
        return;
    };
    let target = match &viewer.displayed {
        // Nothing on screen at all (no thumbnail to stand in): the cursor
        // names what this window is waiting for. A fresh window opening an
        // image another window already holds in RAM runs no decode, so
        // this upload is its only signal.
        DisplayedImage::None => Some(viewer.nav.current().to_path_buf()),
        _ => viewer.displayed_path.clone(),
    };
    let target = target.filter(|path| ImageKey::new(&viewer.source, path) == *key);
    if let Some(path) = target
        && let Some(ram) = shared.store.ram(key)
    {
        let was_animation = viewer.anim_player.is_active_on(&path);
        if was_animation && !viewer.has_resident_texture(&path) {
            // This window has yet to hear that the file changed.
            return;
        }
        if !fits_one_texture(&ram) {
            viewer.rotation = 0;
        }
        let size = turned_size(ram.original_size, viewer.rotation);
        if matches!(viewer.displayed, DisplayedImage::Full { original_size } if original_size == size)
        {
            return;
        }
        if was_animation {
            viewer.anim_player.stop();
            viewer.anim_player.remove(&path);
        }
        show_loaded(viewer, &path, ram.original_size, zoom_mode, viewport);
    }
}

/// Register decoded frames in the shared animation store and lease them into
/// this window, so a second window on this GIF shares the one decode and its
/// decay. The request's decode job is dropped: `on_decoded` resolves the
/// demand from the frames already in hand, which reach every window that
/// leases the image.
/// Playback starts if the GIF is on screen, unless a dormant playback is
/// already in place (a re-decode after a shared eviction): that resumes from
/// where it was on its own once the frames are back. Frames that replace
/// resident ones come from a changed file and play from the start. The
/// AnimDecoded core, shared with the orphaned-completion path so a closed
/// window's decode lands for whichever window waits on it.
pub(crate) fn register_animation(
    viewer: &mut Viewer,
    anim_store: &mut crate::media::store::Store<crate::media::store::Anim>,
    key: ImageKey,
    path: &std::path::Path,
    ram: AnimRam,
) -> Task<AppMessage> {
    let changed = viewer.anim_player.has_cached(path);
    let (lease, _) = anim_store.request(
        key.clone(),
        path.to_path_buf(),
        viewer.source.clone(),
        Tier::InRam,
    );
    anim_store.on_decoded(key, ram);
    viewer.anim_player.insert(path.to_path_buf(), lease);
    if viewer.nav.current() == path && (changed || !viewer.anim_player.is_active_on(path)) {
        viewer
            .anim_player
            .try_start_from_cache(path)
            .map(|t| t.map(AppMessage::Anim))
            .unwrap_or_else(Task::none)
    } else {
        Task::none()
    }
}

/// Swap in a reordered file list, keeping a pending move aimed at the same
/// file. The old index means nothing in the new order, and a target no longer
/// listed abandons the move.
pub(crate) fn replace_files_keeping_pending(viewer: &mut Viewer, files: Vec<PathBuf>) {
    let pending = viewer
        .pending_nav
        .and_then(|i| viewer.nav.files().get(i).cloned());
    viewer.nav.replace_files(files);
    match pending.and_then(|p| viewer.nav.files().iter().position(|f| *f == p)) {
        Some(index) => viewer.pending_nav = Some(index),
        None => viewer.abandon_pending_nav(),
    }
}

/// Whether `ram` draws as a single texture. A larger still is tiled, and tiles
/// cannot turn.
pub(crate) fn fits_one_texture(ram: &RamImage) -> bool {
    match &ram.handle {
        iced::widget::image::Handle::Rgba { width, height, .. } => {
            *width.max(height) <= crate::media::registry::MAX_TEXTURE_DIM
        }
        _ => true,
    }
}

pub(crate) fn update_anim(
    win: &mut Window,
    shared: &mut Shared,
    anim_msg: AnimMessage,
) -> Task<AppMessage> {
    let zoom_mode = shared.config.standard.display.zoom_mode;
    let viewport = win.viewport_size;
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };

    let is_first_frame = matches!(viewer.displayed, DisplayedImage::None)
        || (viewer.pending_since.is_some() && matches!(&anim_msg, AnimMessage::FrameAllocated(..)));

    let (task, ready) = viewer.anim_player.update(anim_msg, viewer.nav.current());

    if let Some(size) = ready {
        let (w, h) = turned_size(size, viewer.rotation);
        let resized = viewer.displayed.original_size() != Some((w, h));
        if (is_first_frame || resized)
            && (!viewer.manual_zoom || zoom_mode != ZoomMode::LockZoomRatio)
        {
            viewer.manual_zoom = false;
            viewer.zoom = compute_zoom(zoom_mode, w, h, viewport);
            viewer.pan = (0.0, 0.0);
        }
        viewer.displayed = DisplayedImage::Animated {
            original_size: (w, h),
        };
        viewer.displayed_path = Some(viewer.nav.current().to_path_buf());
        viewer.pending_since = None;
    }

    // A pending move onto a GIF resolves once its decode lands.
    Task::batch([task.map(AppMessage::Anim), resolve_pending_nav(win, shared)])
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::app::test_support::{empty_app, thumb, viewing_app};

    #[test]
    fn a_turned_animation_stays_turned_from_frame_to_frame() {
        use crate::media::animation::RawFrame;
        use crate::media::pipeline::Source;
        use crate::media::store::{AnimRam, ImageKey, Tier};

        let mut app = viewing_app(&["a.gif"], 0);
        let path = PathBuf::from("a.gif");
        let key = ImageKey::new(&Source::Fs, &path);
        let (lease, _) =
            app.shared
                .anim_store
                .request(key.clone(), path.clone(), Source::Fs, Tier::InRam);
        let frame = || RawFrame {
            left: 0,
            top: 0,
            width: 4,
            height: 2,
            pixels: vec![0; 4 * 2 * 4],
            dispose: gif::DisposalMethod::Keep,
            delay: std::time::Duration::from_millis(100),
        };
        app.shared.anim_store.on_decoded(
            key,
            AnimRam {
                frames: Arc::new(AnimatedImage {
                    width: 4,
                    height: 2,
                    frames: vec![frame(), frame()],
                    thumbnail: None,
                }),
                decode_time: None,
            },
        );
        let player = &mut app.viewer_mut().unwrap().anim_player;
        player.insert(path.clone(), lease);
        let _ = player.try_start_from_cache(&path);

        let show_frame = |app: &mut crate::app::test_support::TestApp| {
            let texture = crate::ui::image_surface::test_keepalive();
            let _ = update_anim(
                &mut app.window,
                &mut app.shared,
                AnimMessage::FrameAllocated(path.clone(), Some(texture)),
            );
            app.viewer().unwrap().displayed.original_size()
        };
        assert_eq!(show_frame(&mut app), Some((4, 2)));
        let _ = crate::components::viewer::update(
            &mut app.window,
            &mut app.shared,
            crate::components::viewer::Message::Rotate(1),
        );
        assert_eq!(show_frame(&mut app), Some((2, 4)));
    }

    #[test]
    fn thumb_loaded_caches_the_blur_and_clears_in_flight() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut()
            .unwrap()
            .in_flight_thumbs
            .insert("a.png".into());
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbLoaded {
                source: Source::Fs,
                path: "a.png".into(),
                urgency: ThumbUrgency::Urgent,
                renews: false,
                result: Ok(thumb(4, 4)),
            },
        );
        assert!(app.shared.thumbs.contains(&thumb_key(
            &crate::media::pipeline::Source::Fs,
            Path::new("a.png")
        )));
        assert!(
            !app.viewer()
                .unwrap()
                .in_flight_thumbs
                .contains(Path::new("a.png"))
        );
    }

    #[test]
    fn a_failed_exact_tile_retries_only_while_its_target_serves() {
        use crate::media::tiles::TileKey;
        let pyramid = crate::ui::image_surface::ResidentImage::tiled(
            (8192, 8192),
            crate::ui::image_surface::test_keepalive(),
        );
        let tiles = pyramid.tiles().unwrap();
        let target = (800, 600);
        let tile = TileKey {
            lod: 0,
            col: 0,
            row: 0,
        };
        tiles.ensure_exact(target);
        assert!(tiles.try_claim_exact(target, tile));
        tiles.settle_exact(target, tile, None);
        // A genuine failure on a live target wants the paced retry. A
        // successful production never does.
        assert!(exact_retry_wanted(tiles, target, true));
        assert!(!exact_retry_wanted(tiles, target, false));
        // Push the target out of the exact cap: a production that bailed
        // against the evicted layer must rest, not retry.
        for i in 0..16 {
            tiles.ensure_exact((100 + i, 100 + i));
        }
        assert!(!exact_retry_wanted(tiles, target, true));
    }

    #[test]
    fn texture_ready_puts_a_first_image_on_screen_without_a_thumb() {
        use crate::media::store::RamImage;
        use iced::widget::image::Handle;

        // Another window already decoded a.png: its RAM sits in the shared
        // store, so this window's open fires only an upload, never a decode.
        // With no thumbnail cached nothing stands in on screen, and the
        // upload's landing is this window's one signal to display.
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let source = crate::media::pipeline::Source::Fs;
        let key = ImageKey::new(&source, Path::new("a.png"));
        let (lease, _) =
            app.shared
                .store
                .request(key.clone(), PathBuf::from("a.png"), source, Tier::Full);
        let _ = app.shared.store.on_decoded(
            key.clone(),
            RamImage {
                handle: Handle::from_rgba(2, 2, vec![0u8; 16]),
                original_size: (2, 2),
                decode_time: None,
            },
        );
        app.viewer_mut()
            .unwrap()
            .cache
            .insert(PathBuf::from("a.png"), lease);
        assert!(matches!(
            app.viewer().unwrap().displayed,
            DisplayedImage::None
        ));

        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::TextureReady {
                key,
                tier: Tier::Full,
                texture: crate::ui::image_surface::test_keepalive(),
            },
        );

        let v = app.viewer().unwrap();
        assert!(matches!(v.displayed, DisplayedImage::Full { .. }));
        assert_eq!(v.displayed_path.as_deref(), Some(Path::new("a.png")));
    }

    #[test]
    fn a_failed_background_thumb_is_remembered() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbLoaded {
                source: Source::Fs,
                path: "b.png".into(),
                urgency: ThumbUrgency::Background,
                renews: false,
                result: Err(crate::media::MediaError::Unsupported),
            },
        );
        assert!(
            app.viewer()
                .unwrap()
                .failed_thumbs
                .contains(Path::new("b.png"))
        );
    }

    #[test]
    fn a_prepared_thumb_settles_only_when_it_finished() {
        use crate::media::MediaError;
        // With no room in memory and no disk store, nothing refires.
        for (result, prepared, failed) in [
            (Ok(()), true, false),
            (Err(MediaError::Unsupported), false, true),
            (Err(MediaError::Cancelled), false, false),
        ] {
            let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
            app.shared.thumbs = crate::media::cache::ImageCache::new(0);
            let path = PathBuf::from("c.png");
            app.viewer_mut()
                .unwrap()
                .in_flight_thumbs
                .insert(path.clone());
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::ThumbPrepared {
                    source: Source::Fs,
                    path: path.clone(),
                    result,
                },
            );
            let v = app.viewer().unwrap();
            assert!(!v.in_flight_thumbs.contains(&path));
            assert_eq!(v.prepared_thumbs.contains(&path), prepared);
            assert_eq!(v.failed_thumbs.contains(&path), failed);
        }
    }

    #[test]
    fn a_jump_to_a_file_being_prepared_asks_for_its_blur() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        // With no room in memory, only the jump can want the file.
        app.shared.thumbs = crate::media::cache::ImageCache::new(0);
        let path = PathBuf::from("c.png");
        let v = app.viewer_mut().unwrap();
        v.in_flight_thumbs.insert(path.clone());
        v.pending_nav = Some(2);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbPrepared {
                source: Source::Fs,
                path: path.clone(),
                result: Ok(()),
            },
        );
        assert!(app.viewer().unwrap().in_flight_thumbs.contains(&path));
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn a_loaded_thumb_does_not_count_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let disk = crate::media::disk_thumbs::DiskThumbs::at(dir.path().to_path_buf());
        app.shared.pipeline = crate::media::pipeline::Pipeline::new(Some(disk));
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbLoaded {
                source: Source::Fs,
                path: "b.png".into(),
                urgency: ThumbUrgency::Background,
                renews: false,
                result: Ok(crate::app::test_support::thumb(2, 2)),
            },
        );
        assert!(app.viewer().unwrap().prepared_thumbs.is_empty());
    }

    #[test]
    fn a_cancelled_thumb_keeps_its_slot_while_a_decode_owns_it() {
        // The cheap-only probe bailed with Cancelled because the in-flight
        // full decode derives the thumbnail. The slot stays parked for it.
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        {
            let v = app.viewer_mut().unwrap();
            v.in_flight.insert("b.png".into());
            v.in_flight_thumbs.insert("b.png".into());
        }
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbLoaded {
                source: Source::Fs,
                path: "b.png".into(),
                urgency: ThumbUrgency::Background,
                renews: false,
                result: Err(crate::media::MediaError::Cancelled),
            },
        );
        let v = app.viewer().unwrap();
        assert!(v.in_flight_thumbs.contains(Path::new("b.png")));
        assert!(!v.failed_thumbs.contains(Path::new("b.png")));
    }

    #[test]
    fn a_cancelled_thumb_with_no_decode_releases_its_slot() {
        // Another window's navigation bumped the shared thumb generation, so
        // the job bailed. This window never cleared its own set: the slot must
        // release here or the cell wedges blank forever.
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer_mut()
            .unwrap()
            .in_flight_thumbs
            .insert("b.png".into());
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ThumbLoaded {
                source: Source::Fs,
                path: "b.png".into(),
                urgency: ThumbUrgency::Background,
                renews: false,
                result: Err(crate::media::MediaError::Cancelled),
            },
        );
        let v = app.viewer().unwrap();
        assert!(!v.in_flight_thumbs.contains(Path::new("b.png")));
        assert!(!v.failed_thumbs.contains(Path::new("b.png")));
    }

    #[test]
    fn file_size_probe_updates_the_current_file() {
        let mut app = viewing_app(&["a.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileSizeProbed("a.png".into(), 4096),
        );
        assert_eq!(app.viewer().unwrap().current_file_size, Some(4096));
    }

    #[test]
    fn a_stale_file_size_probe_is_ignored() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::FileSizeProbed("b.png".into(), 4096),
        );
        assert_eq!(app.viewer().unwrap().current_file_size, None);
    }

    #[test]
    fn refresh_failure_keeps_the_viewer_but_an_empty_folder_closes_it() {
        for files in [None, Some(Vec::new())] {
            let mut app = viewing_app(&["a.png"], 0);
            let _ = super::super::fire_resort(&app.window, &app.shared);
            let request = app.viewer().unwrap().sort_request.get();
            let failed = files.is_none();
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::SortCompleted {
                    files,
                    request,
                    revision: 0,
                    explorer_active: false,
                },
            );
            assert_eq!(app.viewer().is_some(), failed);
        }
    }

    #[test]
    fn sort_only_refreshes_preserve_decode_failures_including_unchanged_orders() {
        for scan_needed in [false, true] {
            for reversed in [false, true] {
                let mut app = viewing_app(&["a.png", "b.png"], 0);
                app.viewer_mut().unwrap().failed_loads.insert(
                    "b.png".into(),
                    LoadFailure::new(Path::new("b.png"), MediaError::Unsupported),
                );
                app.viewer().unwrap().scan_needed.set(scan_needed);
                let _ = super::super::fire_resort(&app.window, &app.shared);
                let request = app.viewer().unwrap().sort_request.get();
                let files = if reversed {
                    vec!["b.png".into(), "a.png".into()]
                } else {
                    vec!["a.png".into(), "b.png".into()]
                };
                let _ = update(
                    &mut app.window,
                    &mut app.shared,
                    Message::SortCompleted {
                        files: Some(files),
                        request,
                        revision: 0,
                        explorer_active: false,
                    },
                );
                assert_eq!(
                    app.viewer()
                        .unwrap()
                        .failed_loads
                        .contains_key(Path::new("b.png")),
                    !scan_needed
                );
            }
        }
    }

    #[test]
    fn failed_filesystem_refresh_keeps_decode_errors_and_the_pending_scan() {
        let mut app = viewing_app(&["a.png"], 0);
        app.viewer_mut().unwrap().failed_loads.insert(
            "a.png".into(),
            LoadFailure::new(Path::new("a.png"), MediaError::Unsupported),
        );
        app.viewer().unwrap().scan_needed.set(true);
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                files: None,
                request,
                revision: 0,
                explorer_active: false,
            },
        );
        assert!(
            app.viewer()
                .unwrap()
                .failed_loads
                .contains_key(Path::new("a.png"))
        );
        assert!(app.viewer().unwrap().scan_needed.get());
    }

    #[test]
    fn external_changes_keep_scroll_and_clear_failed_loads_through_the_shared_queue() {
        let mut app = viewing_app(&["folder/a.png"], 0);
        app.viewer_mut().unwrap().filmstrip_scroll_x = 240.0;
        app.viewer_mut().unwrap().failed_loads.insert(
            "folder/a.png".into(),
            LoadFailure::new(Path::new("folder/a.png"), MediaError::Unsupported),
        );
        let _ = super::super::open::update(
            &mut app.window,
            &mut app.shared,
            crate::app::OpenMessage::DirectoryChanged("folder".into()),
        );
        let request = app.viewer().unwrap().sort_request.get();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                files: Some(vec!["folder/a.png".into(), "folder/b.png".into()]),
                request,
                revision: 0,
                explorer_active: false,
            },
        );
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.len(), 2);
        assert_eq!(viewer.filmstrip_scroll_x, 240.0);
        assert!(viewer.failed_loads.is_empty());
        assert!(!viewer.sort_in_flight.get());
    }

    #[test]
    fn deleting_the_current_file_during_a_sort_moves_the_display() {
        let mut app = viewing_app(&["a.png", "b.png"], 1);
        app.viewer_mut().unwrap().displayed_path = Some("b.png".into());
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                files: Some(vec!["a.png".into()]),
                request,
                revision: 0,
                explorer_active: false,
            },
        );
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.current(), Path::new("a.png"));
        assert_ne!(viewer.displayed_path.as_deref(), Some(Path::new("b.png")));
    }

    #[test]
    fn resort_replaces_the_file_order() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Resorted(vec!["c.png".into(), "b.png".into(), "a.png".into()]),
        );
        assert_eq!(app.viewer().unwrap().nav.files()[0], PathBuf::from("c.png"));
    }

    #[cfg(windows)]
    #[test]
    fn focus_sort_refresh_preserves_scrolled_filmstrip_when_order_is_unchanged() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        app.shared.config.standard.display.explorer_sort = true;
        app.shared.config.standard.chrome.filmstrip = true;
        app.viewer_mut().unwrap().filmstrip_scroll_x = 240.0;
        for explorer_active in [true, false] {
            for focused in [false, true] {
                let _ = super::super::window::update(
                    &mut app.window,
                    &mut app.shared,
                    super::super::window::Message::Focused(focused),
                );
            }
            let viewer = app.viewer().unwrap();
            let request = viewer.sort_request.get();
            assert_ne!(request, 0);
            let files = viewer.nav.files().to_vec();
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::SortCompleted {
                    revision: 0,
                    files: Some(files),
                    request,
                    explorer_active,
                },
            );
            let viewer = app.viewer().unwrap();
            assert_eq!(viewer.filmstrip_scroll_x, 240.0);
            assert_eq!(viewer.nav.cursor(), 0);
            assert_eq!(viewer.explorer_sort_active, explorer_active);
        }
    }

    #[test]
    fn unchanged_initial_container_sort_still_selects_the_first_file() {
        let mut app = viewing_app(&["a.png", "b.png"], 1);
        app.viewer_mut().unwrap().resort_to_first = true;
        let files = app.viewer().unwrap().nav.files().to_vec();
        let _ = update(&mut app.window, &mut app.shared, Message::Resorted(files));
        assert_eq!(app.viewer().unwrap().nav.cursor(), 0);
        assert!(!app.viewer().unwrap().resort_to_first);
    }

    #[test]
    fn stale_sort_cannot_replace_the_current_order_or_detection_state() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.viewer().unwrap().sort_request.set(2);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                revision: 0,
                files: Some(vec!["b.png".into(), "a.png".into()]),
                request: 1,
                explorer_active: true,
            },
        );
        assert_eq!(app.viewer().unwrap().nav.files()[0], PathBuf::from("a.png"));
        assert!(!app.viewer().unwrap().explorer_sort_active);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                revision: 0,
                files: Some(vec!["b.png".into(), "a.png".into()]),
                request: 2,
                explorer_active: true,
            },
        );
        assert_eq!(app.viewer().unwrap().nav.files()[0], PathBuf::from("b.png"));
        assert_eq!(
            app.viewer().unwrap().nav.current(),
            std::path::Path::new("a.png")
        );
        assert!(app.viewer().unwrap().explorer_sort_active);
    }

    #[test]
    fn overlapping_sort_requests_schedule_only_one_trailing_refresh() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        for _ in 0..20 {
            let _ = super::super::fire_resort(&app.window, &app.shared);
        }
        assert_eq!(app.viewer().unwrap().sort_request.get(), request);
        assert!(app.viewer().unwrap().sort_again.get());
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                revision: 0,
                files: Some(vec!["b.png".into(), "a.png".into()]),
                request,
                explorer_active: false,
            },
        );
        // The finished order shows at once, with the trailing refresh behind it.
        let viewer = app.viewer().unwrap();
        assert_eq!(viewer.nav.files()[0], PathBuf::from("b.png"));
        assert_ne!(viewer.sort_request.get(), request);
        assert!(viewer.sort_in_flight.get());
        assert!(!viewer.sort_again.get());
        let request = viewer.sort_request.get();
        let revision = viewer.nav.revision();
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                revision,
                files: Some(vec!["a.png".into(), "b.png".into()]),
                request,
                explorer_active: false,
            },
        );
        assert!(!app.viewer().unwrap().sort_in_flight.get());
        assert_eq!(app.viewer().unwrap().nav.files()[0], PathBuf::from("a.png"));
    }

    #[test]
    fn a_folder_that_never_goes_quiet_still_updates_the_list() {
        let mut app = viewing_app(&["folder/0.png"], 0);
        let changed = |app: &mut crate::app::test_support::TestApp| {
            let _ = super::super::open::update(
                &mut app.window,
                &mut app.shared,
                crate::app::OpenMessage::DirectoryChanged("folder".into()),
            );
        };
        changed(&mut app);
        let mut files = vec![PathBuf::from("folder/0.png")];
        for i in 1..=5 {
            // Another change lands before each refresh finishes.
            changed(&mut app);
            files.push(format!("folder/{i}.png").into());
            let viewer = app.viewer().unwrap();
            let (request, revision) = (viewer.sort_request.get(), viewer.nav.revision());
            let _ = update(
                &mut app.window,
                &mut app.shared,
                Message::SortCompleted {
                    files: Some(files.clone()),
                    request,
                    revision,
                    explorer_active: false,
                },
            );
            let viewer = app.viewer().unwrap();
            assert_eq!(viewer.nav.files(), files);
            // The change that landed mid-refresh still gets its own scan.
            assert!(viewer.sort_in_flight.get());
            assert!(viewer.scan_needed.get());
        }
    }

    #[test]
    fn sort_result_cannot_restore_a_removed_file() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        app.viewer_mut()
            .unwrap()
            .nav
            .remove(std::path::Path::new("b.png"));
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                revision: 0,
                files: Some(vec!["b.png".into(), "a.png".into()]),
                request,
                explorer_active: true,
            },
        );
        assert_eq!(app.viewer().unwrap().nav.files(), &[PathBuf::from("a.png")]);
    }

    #[test]
    fn sort_result_cannot_undo_a_rename() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = super::super::fire_resort(&app.window, &app.shared);
        let request = app.viewer().unwrap().sort_request.get();
        app.viewer_mut()
            .unwrap()
            .nav
            .rename(std::path::Path::new("b.png"), "c.png".into());
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SortCompleted {
                files: Some(vec!["b.png".into(), "a.png".into()]),
                request,
                revision: 0,
                explorer_active: true,
            },
        );
        assert_eq!(
            app.viewer().unwrap().nav.files(),
            &[PathBuf::from("a.png"), PathBuf::from("c.png")]
        );
        assert_ne!(app.viewer().unwrap().sort_request.get(), request);
    }

    #[test]
    fn a_broken_file_becomes_a_navigable_error_stop() {
        use std::io::Write;

        use tempfile::TempDir;
        // Real files so the not-found backstop doesn't fire. The cursor starts
        // on `a` with a pending move onto the (undecodable) `b`.
        let dir = TempDir::new().unwrap();
        let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
        for p in [&a, &b] {
            std::fs::File::create(p)
                .unwrap()
                .write_all(b"not really a png")
                .unwrap();
        }
        let (a_s, b_s) = (
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        );
        let mut app = viewing_app(&[&a_s, &b_s], 0);
        {
            let v = app.viewer_mut().unwrap();
            v.pending_nav = Some(1);
            v.pending_since = Some(iced::time::Instant::now());
        }

        let key = ImageKey::new(&crate::media::pipeline::Source::Fs, &b);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DecodeFailed {
                key,
                path: b.clone(),
                err: crate::media::MediaError::Decode("bad".into()),
            },
        );

        let v = app.viewer().unwrap();
        // The cursor crossed onto the broken file rather than stalling before it,
        // and the file now shows an error instead of nothing.
        assert_eq!(v.nav.cursor(), 1);
        assert!(matches!(v.displayed, DisplayedImage::Error(_)));
        assert!(v.failed_loads.contains_key(b.as_path()));
        // `dir` (a TempDir) removes itself on drop.
    }

    #[test]
    fn a_finished_decode_releases_the_thumb_slot() {
        use crate::media::store::RamImage;
        use iced::widget::image::Handle;

        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let source = crate::media::pipeline::Source::Fs;
        let key = ImageKey::new(&source, Path::new("b.png"));
        let (lease, _) =
            app.shared
                .store
                .request(key.clone(), PathBuf::from("b.png"), source, Tier::Full);
        {
            let v = app.viewer_mut().unwrap();
            v.cache.insert(PathBuf::from("b.png"), lease);
            v.in_flight.insert("b.png".into());
            // The cheap-only probe parked this slot for the decode to fill.
            v.in_flight_thumbs.insert("b.png".into());
        }
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Decoded {
                key,
                path: "b.png".into(),
                ram: Box::new(RamImage {
                    handle: Handle::from_rgba(2, 2, vec![0u8; 16]),
                    original_size: (2, 2),
                    decode_time: None,
                }),
                thumb: Some(thumb(2, 2)),
            },
        );
        let v = app.viewer().unwrap();
        assert!(!v.in_flight.contains(Path::new("b.png")));
        assert!(!v.in_flight_thumbs.contains(Path::new("b.png")));
    }

    #[test]
    fn a_failed_decode_releases_the_thumb_slot() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        {
            let v = app.viewer_mut().unwrap();
            v.in_flight.insert("b.png".into());
            v.in_flight_thumbs.insert("b.png".into());
        }
        let key = ImageKey::new(&crate::media::pipeline::Source::Fs, Path::new("b.png"));
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DecodeFailed {
                key,
                path: "b.png".into(),
                err: crate::media::MediaError::Decode("bad".into()),
            },
        );
        let v = app.viewer().unwrap();
        assert!(!v.in_flight.contains(Path::new("b.png")));
        assert!(!v.in_flight_thumbs.contains(Path::new("b.png")));
    }

    #[test]
    fn a_thumb_from_a_closed_archive_is_dropped() {
        // Two archives with the same entry names. Nothing here decodes them.
        let dir = tempfile::TempDir::new().unwrap();
        let open = |name: &str| {
            let path = dir.path().join(name);
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for entry in ["a.png", "b.png"] {
                writer
                    .start_file(entry, zip::write::SimpleFileOptions::default())
                    .unwrap();
            }
            writer.finish().unwrap();
            Source::Archive(
                crate::media::archive::ArchiveIndex::open(&path)
                    .unwrap()
                    .into(),
            )
        };
        let (closed, current) = (open("one.zip"), open("two.zip"));
        let path = PathBuf::from("b.png");
        let loaded = |result| Message::ThumbLoaded {
            source: closed.clone(),
            path: path.clone(),
            urgency: ThumbUrgency::Background,
            renews: false,
            result,
        };
        let prepared = |result| Message::ThumbPrepared {
            source: closed.clone(),
            path: path.clone(),
            result,
        };
        let failure = || crate::media::MediaError::Unsupported;
        for message in [
            loaded(Ok(crate::app::test_support::thumb(2, 2))),
            loaded(Err(failure())),
            prepared(Ok(())),
            prepared(Err(failure())),
        ] {
            let mut app = viewing_app(&["a.png", "b.png"], 0);
            let v = app.viewer_mut().unwrap();
            v.source = current.clone();
            v.in_flight_thumbs.insert(path.clone());
            let _ = update(&mut app.window, &mut app.shared, message);
            let v = app.viewer().unwrap();
            assert!(v.in_flight_thumbs.contains(&path), "its own job still runs");
            assert!(!app.shared.thumbs.contains(&thumb_key(&current, &path)));
            assert!(v.prepared_thumbs.is_empty());
            assert!(v.failed_thumbs.is_empty());
        }
    }

    #[test]
    fn an_archive_entry_that_fails_to_decode_stays_listed_with_an_error() {
        use std::io::Write;

        use tempfile::TempDir;

        // A real zip, since ArchiveIndex only builds from one. Entry contents
        // never decode here, so junk bytes are enough.
        let dir = TempDir::new().unwrap();
        let zip_path = dir.path().join("photos.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for name in ["a.png", "b.png"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"not really a png").unwrap();
        }
        writer.finish().unwrap();

        let index =
            std::sync::Arc::new(crate::media::archive::ArchiveIndex::open(&zip_path).unwrap());
        let entries = index.image_entries();
        let start = entries[0].clone();
        let nav = crate::nav::Nav::new(entries, &start).unwrap();
        let viewer = crate::app::state::Viewer::new(
            nav,
            crate::media::pipeline::Source::Archive(index),
            crate::anim::AnimPlayer::new(),
        );
        let mut app = empty_app();
        app.window.session = Session::Viewing(Box::new(viewer));

        let entry = app.viewer().unwrap().nav.current().to_path_buf();
        let key = ImageKey::new(&app.viewer().unwrap().source, &entry);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::DecodeFailed {
                key,
                path: entry.clone(),
                err: crate::media::MediaError::Decode("bad".into()),
            },
        );

        let v = app.viewer().unwrap();
        // The entry name never exists on disk, but it was not deleted: it must
        // stay listed and show an error stop, not silently vanish.
        assert_eq!(v.nav.len(), 2);
        assert!(v.failed_loads.contains_key(entry.as_path()));
        assert!(matches!(v.displayed, DisplayedImage::Error(_)));
    }

    #[test]
    fn a_resort_remaps_a_pending_move_to_the_same_file() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        // Aimed at b.png, which the resort moves to index 2.
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Resorted(vec!["c.png".into(), "a.png".into(), "b.png".into()]),
        );
        assert_eq!(app.viewer().unwrap().pending_nav, Some(2));
    }

    #[test]
    fn a_resort_abandons_a_pending_move_whose_target_vanished() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        app.viewer_mut().unwrap().pending_nav = Some(1);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Resorted(vec!["a.png".into(), "c.png".into()]),
        );
        assert!(app.viewer().unwrap().pending_nav.is_none());
    }
}
