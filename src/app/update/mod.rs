//! Update function: handles messages, mutates state, fires async tasks.
//!
//! Navigation NEVER blocks: every keypress moves the cursor immediately.
//! A cache hit displays instantly. A miss keeps the previous image on
//! screen and fires a cancellable load. Whatever load finishes for the
//! path under the cursor wins ("latest wins" by path equality).

mod beside;
mod copy_image;
pub(crate) mod decay;
pub(super) mod file_ops;
pub(crate) mod media;
pub(super) mod media_tasks;
pub(super) mod navigation;
pub(crate) mod open;
mod refresh;
pub(super) mod settings;
pub(crate) mod video_flow;
pub(crate) mod window;
#[cfg(target_os = "windows")]
mod working_set;

use std::path::PathBuf;

use iced::Task;

use crate::components::toasts::{Message as ToastMessage, Toast, ToastKind};
use crate::config::AppConfig;
use crate::i18n::fl;
use crate::media::pipeline::Pipeline;
use crate::media::store::Tier;

pub(crate) use copy_image::{CopyOrder, copy_image, write, write_text};
pub(crate) use file_ops::{
    allow_file_op, change_file, copy_bitmap, copy_rgba_bitmap, fire_delete, purge_disk_thumbs,
    rename_file, validate_rename,
};
pub(crate) use media_tasks::view_target;
pub(crate) use media_tasks::{
    fire_exif, fire_load, fire_prefetch, fire_thumb, fire_thumbnailer, fire_tiles, refresh_thumbs,
    run_jobs, run_jobs_at, set_prefetch_scaler, set_thumbnail_budget, settle_tiles, show_loaded,
    show_placeholder_or_clear, stand_in, try_start_shared_anim,
};
#[cfg(any(feature = "favorites", feature = "folder-panel"))]
pub(crate) use navigation::open_at;
pub(crate) use navigation::open_path;
#[cfg(feature = "favorites")]
pub(crate) use navigation::resolve_sort;
pub(crate) use navigation::{
    complete_navigation, fire_resort, fire_resort_if_changed, navigate, open_viewer,
    resolve_pending_nav, scrub_to,
};
pub(crate) use settings::{probe_disk_cache_size, save_config};

use super::message::{
    is_background_message, is_context_menu_message, is_gallery_blocked, is_image_action,
    is_menu_message, is_modal_blocked,
};
use super::state::Direction;
use super::{App, Envelope, Message, Shared, ViewerMessage, Window};

/// Where a navigation lands: one step in a direction, or an absolute index.
pub(crate) enum NavTarget {
    Delta(Direction),
    Index(usize),
}

/// Daemon update: route a per-window message to its window, or handle a
/// window-lifecycle event, then let the store reconcile any image whose demand a
/// dropped lease lowered (navigation, decay, window close).
pub fn update(app: &mut App, envelope: Envelope) -> Task<Envelope> {
    let change = crate::components::favorites::change_in(&envelope);
    // Galleries share what they load and take turns loading it, so one window's
    // progress can leave the others with something to do.
    let shared_progress = match &envelope {
        Envelope::Win(_, Message::Gallery(message)) => message.is_shared(),
        Envelope::Closed(_) => true,
        _ => false,
    };
    let task = route(app, envelope);
    let store = pump_store(app);
    let favorites = change.map_or_else(Task::none, |(id, change)| {
        crate::components::favorites::share(app, id, change)
    });
    let store = if shared_progress {
        Task::batch([store, refresh_galleries(app)])
    } else {
        store
    };
    // A focus/minimize change may have moved the whole app into (or out of) the
    // background, so re-evaluate the working-set trim.
    #[cfg(target_os = "windows")]
    let trim = working_set::reconcile(app);
    #[cfg(not(target_os = "windows"))]
    let trim = Task::none();
    Task::batch([task, store, favorites, trim])
}

fn refresh_galleries(app: &mut App) -> Task<Envelope> {
    let shared = &mut app.shared;
    Task::batch(
        app.windows
            .iter_mut()
            .filter(|(_, win)| win.gallery_open())
            .map(|(id, win)| Envelope::wrap(*id, crate::components::gallery::refresh(win, shared))),
    )
}

fn route(app: &mut App, envelope: Envelope) -> Task<Envelope> {
    match envelope {
        Envelope::Win(from, Message::Open(open::Message::NewWindow(target))) => {
            beside::open(app, from, target)
        }
        #[cfg(feature = "gallery")]
        Envelope::Win(_, message @ Message::Gallery(super::GalleryMessage::Changed(_))) => {
            let App { shared, windows } = app;
            Task::batch(windows.iter_mut().map(|(id, win)| {
                let renewed = dispatch(win, shared, message.clone());
                Envelope::wrap(*id, renewed)
            }))
        }
        Envelope::Win(id, message) => {
            #[cfg(feature = "disk-thumbs")]
            if let Message::Settings(crate::app::SettingsMessage::DiskThumbsCleared) = &message {
                for viewer in app.windows.values_mut().filter_map(Window::viewer_mut) {
                    viewer.forget_prepared_thumbs();
                }
            }
            let is_animation =
                matches!(&message, Message::Media(media::Message::AnimDecoded { .. }));
            let Some(win) = app
                .windows
                .get_mut(&id)
                .filter(|win| win.viewer().is_some() || !is_animation)
            else {
                // The window or its file closed mid-flight, but a store
                // completion still owns shared state: dropping it would leave
                // the entry's pending mark set, wedging the image for every
                // other window.
                return orphaned_media(app, message);
            };
            let vp_before = win.viewport_size;
            let window_before = win.window_size;
            let shows_image = super::measure::displays_image(&message);
            // A shared completion routes to the window that fired the job,
            // but other windows can be waiting on the same file. Sweep them
            // after the owner's dispatch, so the shared state is installed.
            let anim_landed = match &message {
                Message::Media(media::Message::AnimDecoded { key, path, .. }) => {
                    let replaced = app.shared.anim_store.tier(key) > Tier::Evicted;
                    Some((path.clone(), replaced))
                }
                _ => None,
            };
            let texture_landed = match &message {
                Message::Media(media::Message::TextureReady { key, .. }) => Some(key.clone()),
                _ => None,
            };
            // Only toolbar interactions can change sorting in a window message.
            // Config reloads are handled separately by apply_config.
            let sort_before = matches!(&message, Message::Toolbar(_))
                .then(|| app.shared.config.standard.display.clone());
            let strip_before = app.shared.config.standard.chrome.filmstrip;
            let task = dispatch(win, &mut app.shared, message);
            // Remeasure the image area when an image lands on screen or a chrome toggle
            // moves the viewport without a resize. Not during a resize: the calibrated
            // estimate already tracks the true area there, and running the layout
            // operation every resize frame fights iced's live resize (a visible pulse).
            let toggled = win.viewport_size != vp_before && win.window_size == window_before;
            let task = if shows_image || toggled {
                Task::batch([task, super::measure::image_area(win)])
            } else {
                task
            };
            let wrapped = Envelope::wrap(id, task);
            let wrapped = if let Some(before) = sort_before
                .filter(|before| sorting_changed(before, &app.shared.config.standard.display))
            {
                let mut tasks = vec![wrapped];
                for (&other_id, other) in &app.windows {
                    if other_id != id {
                        tasks.push(Envelope::wrap(
                            other_id,
                            fire_resort_if_changed(other, &app.shared, &before),
                        ));
                    }
                }
                Task::batch(tasks)
            } else {
                wrapped
            };
            // The strip setting is shared, so showing it here brings it back in
            // the other windows too, each at its own cursor.
            let wrapped = if !strip_before && app.shared.config.standard.chrome.filmstrip {
                let mut tasks = vec![wrapped];
                for (&other_id, other) in app.windows.iter_mut() {
                    if other_id != id {
                        let scroll = crate::components::filmstrip::show_at_cursor(other);
                        tasks.push(Envelope::wrap(other_id, scroll));
                    }
                }
                Task::batch(tasks)
            } else {
                wrapped
            };
            let wrapped = match texture_landed {
                Some(key) => Task::batch([wrapped, show_landed_texture(app, Some(id), &key)]),
                None => wrapped,
            };
            match anim_landed {
                Some((path, replaced)) => {
                    Task::batch([wrapped, start_waiting_anims(app, Some(id), &path, replaced)])
                }
                None => wrapped,
            }
        }
        // Replay maximize/fullscreen now the window exists, not at open where it
        // races creation. Use the config: the window's own flag was reset by the
        // placement query that runs first.
        Envelope::Opened(id) => super::boot::replay_window_state(
            id,
            app.shared.config.managed.window.maximized,
            app.shared.config.managed.window.fullscreen,
            super::theme(app, id).palette().background,
            None,
        ),
        Envelope::OpenedBeside { id, from } => beside::opened(app, id, from),
        Envelope::Closed(id) => {
            app.windows.remove(&id);
            app.shared.pipeline.drop_scope(id);
            crate::ui::image_surface::forget_window_scale(id);
            // A daemon keeps running with no windows, so exit once the last one
            // is gone. iced::exit() does not terminate when the last window
            // closed while minimized (the idle winit loop never processes it),
            // so the process would linger holding the IPC socket. Exit directly.
            if app.windows.is_empty() {
                std::process::exit(0);
            }
            Task::none()
        }
        Envelope::Forwarded(path) => open_new_window(app, path),
        Envelope::SystemOpen(paths) => open_from_system(app, paths),
        // A live config edit reparsed cleanly. Ignore one equal to the in-memory
        // config (the app's own save tripping the watcher). Otherwise apply it.
        Envelope::ConfigReloaded(config) => {
            if *config != app.shared.config {
                return apply_config(app, *config);
            }
            Task::none()
        }
        Envelope::ConfigInvalid => config_invalid_toast(app),
        Envelope::VideoTick => {
            let mut tasks = Vec::new();
            for (&id, win) in app.windows.iter_mut() {
                if video_flow::drives_shared_tick(win) {
                    tasks.push(Envelope::wrap(id, video_flow::tick(win, &mut app.shared)));
                }
            }
            Task::batch(tasks)
        }
        #[cfg(target_os = "windows")]
        Envelope::TrimWorkingSet(generation) => working_set::on_timer(app, generation),
    }
}

pub(crate) fn sorting_changed(
    a: &crate::config::DisplayConfig,
    b: &crate::config::DisplayConfig,
) -> bool {
    #[cfg(windows)]
    if a.explorer_sort != b.explorer_sort {
        return true;
    }
    a.sort_key != b.sort_key || a.sort_desc != b.sort_desc
}

/// Adopt a hand-edited config across the whole app: re-theme (read live from the
/// config at render), recompute every viewport (chrome/zoom-mode changes shift
/// it), and let the decay tiers pick up the new values on their next pass. Window
/// geometry only takes effect on the next window.
fn apply_config(app: &mut App, config: AppConfig) -> Task<Envelope> {
    let sort_before = app.shared.config.standard.display.clone();
    let sort_changed = sorting_changed(&sort_before, &config.standard.display);
    let strip_shown =
        !app.shared.config.standard.chrome.filmstrip && config.standard.chrome.filmstrip;
    let had_favorites = crate::components::favorites::is_enabled(&app.shared);
    adopt_runtime_config(&app.shared.pipeline, &config);
    app.shared.config = config;
    let mut tasks = Vec::new();
    for (id, win) in app.windows.iter_mut() {
        if sort_changed {
            tasks.push(Envelope::wrap(
                *id,
                fire_resort_if_changed(win, &app.shared, &sort_before),
            ));
        }
        super::recalc_viewport(win, &app.shared);
        crate::components::folder_panel::on_config_change(win, &app.shared);
        let gallery = crate::components::gallery::on_config_change(win, &mut app.shared);
        tasks.push(Envelope::wrap(*id, gallery));
        // A chrome or zoom-mode change moves the placement, like a resize.
        tasks.push(Envelope::wrap(*id, settle_tiles(win)));
        if strip_shown {
            let scroll = crate::components::filmstrip::show_at_cursor(win);
            tasks.push(Envelope::wrap(*id, scroll));
        }
    }
    let thumbnail_budget = app.shared.config.advanced.resource.thumbnail_budget();
    if thumbnail_budget != app.shared.thumbs.budget() {
        tasks.extend(set_thumbnail_budget(app, thumbnail_budget));
    }
    tasks.push(crate::components::favorites::on_config_change(
        app,
        had_favorites,
    ));
    Task::batch(tasks)
}

/// Push the config's resource knobs (large-image RAM budget, prefetch scaler and
/// parallelism) into the live pipeline, and switch to its language. Boot and a live config reload adopt them
/// the same way.
pub(crate) fn adopt_runtime_config(pipeline: &Pipeline, config: &AppConfig) {
    pipeline.set_ram_budget(
        config
            .advanced
            .resource
            .large_image_ram_budget
            .resolve(crate::config::total_system_ram()),
    );
    set_prefetch_scaler(config.advanced.resource.prefetch_scaler);
    pipeline.set_prefetch_parallelism(config.advanced.resource.prefetch_parallelism);
    crate::i18n::set(config.standard.display.language);
}

/// Warn that a live config edit no longer parses, on the focused window (or any
/// window). The current settings stay in effect.
fn config_invalid_toast(app: &mut App) -> Task<Envelope> {
    let target = app
        .windows
        .iter()
        .find(|(_, w)| w.focused)
        .map(|(id, _)| *id)
        .or_else(|| app.windows.keys().next().copied());
    let Some(id) = target else {
        return Task::none();
    };
    let Some(win) = app.windows.get_mut(&id) else {
        return Task::none();
    };
    Envelope::wrap(
        id,
        push_toast(
            win,
            &mut app.shared,
            ToastKind::Error,
            fl!("config-invalid"),
        ),
    )
}

/// Drain the store's drop-fed dirty queue and run whatever re-mint a lowered
/// demand calls for (re-uploading a now-smaller texture as a higher tier is
/// released). Sync demotes and evictions already happened on the lease drop. This
/// fires only the async re-mints, which touch the shared cell, not any window's
/// display, so they route through any live window. O(keys dirtied), never a scan.
fn pump_store(app: &mut App) -> Task<Envelope> {
    // Reconcile dropped animation leases: free a GIF's shared frames once its last
    // holder let go. This pump only ever frees (demand falls on a drop, never rises),
    // so it yields no jobs to run. Draining it is enough.
    let _ = app.shared.anim_store.pump();
    crate::components::gallery::collect(&mut app.shared);
    let outcome = app.shared.store.pump();
    run_shared_jobs(app, outcome)
}

/// Show the texture that just landed in every window waiting on it, except
/// `skip`, which the completion already handled.
fn show_landed_texture(
    app: &mut App,
    skip: Option<iced::window::Id>,
    key: &crate::media::store::ImageKey,
) -> Task<Envelope> {
    let mut tasks = Vec::new();
    for (&wid, win) in app.windows.iter_mut() {
        if Some(wid) != skip {
            media::promote_if_waiting(win, &app.shared, key);
            // A new pyramid starts without the tiles this view needs.
            tasks.push(Envelope::wrap(wid, fire_tiles(win, &app.shared)));
        }
    }
    Task::batch(tasks)
}

/// Apply a store completion whose window or viewer no longer exists. The shared
/// cell, tier, and pending mark move exactly as they would have. Only the closed
/// window's display effects are dropped.
fn orphaned_media(app: &mut App, message: Message) -> Task<Envelope> {
    // An archive-video extraction that outlives its window wrote a real temp
    // file. Wrap it in a guard so it is deleted, like the navigated-away path.
    if let Message::VideoControls(crate::components::video_controls::Message::Extracted {
        result: Ok(temp),
        ..
    }) = message
    {
        drop(crate::video::TempFileGuard::new(temp));
        return Task::none();
    }
    let Message::Media(message) = message else {
        return Task::none();
    };
    if let media::Message::ThumbLoaded {
        source,
        path,
        renews: true,
        ..
    } = &message
    {
        let key = crate::media::pipeline::thumb_key(source, path);
        app.shared.thumbs.mark_outdated(key);
        return Task::none();
    }
    // An animation the closed window decoded can have other windows waiting
    // on it (their still leases went inert when the store forgot the key), or
    // playing an older version. Register the frames through one of them instead
    // of dropping them, then start any others.
    if let media::Message::AnimDecoded {
        key,
        path,
        anim,
        decode_time,
        ..
    } = &message
    {
        let stale = app.shared.store.is_stale(key);
        app.shared.store.abandon(key);
        let on_screen = |win: &Window| win.viewer().is_some_and(|v| v.nav.current() == *path);
        let leases = |win: &Window| win.viewer().is_some_and(|v| v.anim_player.has_cached(path));
        let adopter = app
            .windows
            .iter_mut()
            .filter(|(_, win)| on_screen(win) || leases(win))
            .max_by_key(|(_, win)| on_screen(win))
            .and_then(|(&wid, win)| Some((wid, win.viewer_mut()?)));
        let Some((wid, viewer)) = adopter else {
            // Nobody waits on the frames, so they drop here, exactly as if
            // no window had ever asked.
            return Task::none();
        };
        viewer.cache.remove(path);
        let replaced = app.shared.anim_store.tier(key) > Tier::Evicted;
        let ram = crate::media::store::AnimRam {
            frames: anim.clone(),
            decode_time: Some(*decode_time),
        };
        let play =
            media::register_animation(viewer, &mut app.shared.anim_store, key.clone(), path, ram);
        let waiting = start_waiting_anims(app, Some(wid), path, replaced);
        let again = match app.windows.get_mut(&wid) {
            Some(win) if stale => refresh::files_changed(win, &mut app.shared, [path.clone()]),
            _ => Task::none(),
        };
        return Task::batch([
            Envelope::wrap(wid, play),
            waiting,
            Envelope::wrap(wid, again),
        ]);
    }
    let Some(outcome) = apply_store_transition(&mut app.shared, &message) else {
        return Task::none();
    };
    let jobs = run_shared_jobs(app, outcome);
    match message {
        media::Message::TextureReady { key, .. } => {
            Task::batch([jobs, show_landed_texture(app, None, &key)])
        }
        _ => jobs,
    }
}

/// Start playback in every window sitting on `path` whose animation is not
/// running yet, reusing the just-registered shared frames. Their still
/// leases went inert when the still store forgot the key, so they are
/// dropped here. `skip` is the window the completion already handled. When the
/// frames `replaced` those of an older version of the file, windows already
/// playing it start over.
fn start_waiting_anims(
    app: &mut App,
    skip: Option<iced::window::Id>,
    path: &std::path::Path,
    replaced: bool,
) -> Task<Envelope> {
    let mut tasks = Vec::new();
    for (&wid, win) in app.windows.iter_mut() {
        if Some(wid) == skip {
            continue;
        }
        let Some(viewer) = win.viewer_mut() else {
            continue;
        };
        if viewer.nav.current() != path {
            continue;
        }
        viewer.cache.remove(path);
        let play = if replaced && viewer.anim_player.is_active_on(path) {
            viewer.anim_player.try_start_from_cache(path)
        } else {
            try_start_shared_anim(&mut app.shared.anim_store, viewer, path)
        };
        if let Some(task) = play {
            tasks.push(Envelope::wrap(wid, task.map(Message::Anim)));
        }
    }
    Task::batch(tasks)
}

/// The store-state transition a media completion drives, with no window display
/// effects: install a decode or an upload, clear a failure, or forget an
/// animation. `orphaned_media` runs exactly this when the completion's window is
/// gone. The live `media::update` handler runs the same core before its own
/// display work, and should route through this helper too (it lives in
/// `media.rs`, outside this refactor's touch set). Returns the store's re-mint
/// jobs, or `None` for a message that drives no still-store transition.
fn apply_store_transition(
    shared: &mut Shared,
    message: &media::Message,
) -> Option<crate::media::store::StoreOutcome> {
    let outcome = match message {
        media::Message::Decoded { key, ram, .. } => {
            shared.store.on_decoded(key.clone(), (**ram).clone())
        }
        media::Message::TextureReady { key, tier, texture } => {
            shared.store.on_minted(key.clone(), *tier, texture.clone())
        }
        media::Message::MintFailed { key } => shared.store.on_mint_failed(key),
        media::Message::DecodeFailed { key, err, .. } => shared
            .store
            .on_decode_failed(key, matches!(err, crate::media::MediaError::Cancelled)),
        // AnimDecoded is intercepted by `orphaned_media` before this runs:
        // adopting the frames needs the windows, which this helper never sees.
        _ => return None,
    };
    Some(outcome)
}

/// Run store jobs that belong to no particular window through any live one.
fn run_shared_jobs(app: &mut App, outcome: crate::media::store::StoreOutcome) -> Task<Envelope> {
    if outcome.jobs.is_empty() {
        return Task::none();
    }
    let target = app
        .windows
        .iter()
        .find(|(_, w)| w.viewer().is_some())
        .map(|(id, w)| (*id, w.viewport_size));
    let Some((id, view)) = target else {
        return Task::none();
    };
    let pipeline = app.shared.pipeline.clone();
    // These jobs belong to no window: run them under the pipeline's shared
    // scope, which no window's bump reaches, so navigating any window never
    // cancels them. `id` is only where the completion routes, not the scope.
    let task = run_jobs(
        pipeline.shared_scope(),
        outcome.jobs,
        &pipeline,
        crate::media::pipeline::Lane::Prefetch,
        view,
    );
    Envelope::wrap(id, task)
}

/// Open an empty window with the geometry in `config`, and `set_up` its state.
fn add_window(
    app: &mut App,
    config: &AppConfig,
    set_up: impl FnOnce(&mut Window),
) -> (iced::window::Id, Task<iced::window::Id>) {
    let (id, opened) = iced::window::open(super::boot::window_settings(config));
    let mut win = super::boot::new_window(id, config);
    set_up(&mut win);
    super::recalc_viewport(&mut win, &app.shared);
    app.windows.insert(id, win);
    (id, opened)
}

/// Open a new window for a forwarded launch at the last-saved size (the OS
/// places it). A forward with no path opens an empty window.
fn open_new_window(app: &mut App, path: Option<PathBuf>) -> Task<Envelope> {
    let opening_since = path.is_some().then(iced::time::Instant::now);
    let config = app.shared.config.clone();
    let (id, opened) = add_window(app, &config, |win| {
        #[cfg(windows)]
        {
            win.explorer_source = crate::platform::explorer_sort::foreground_window();
        }
        win.opening_since = opening_since;
    });
    let open = match path.zip(opening_since) {
        Some((path, opening_since)) => {
            let disk = app.shared.pipeline.disk();
            let load = open_path(path, &config.standard.display, opening_since, disk);
            Envelope::wrap(id, load)
        }
        None => Task::none(),
    };
    // A forwarded window must come to the front: open it, then steal focus once
    // it exists, so a later launch never opens behind the current window.
    Task::batch([
        opened
            .map(Envelope::Opened)
            .chain(iced::window::gain_focus(id)),
        open,
    ])
}

/// Open files the OS handed to the running app. The first takes over an
/// untouched empty window, since launching by double-click has already opened
/// one. The rest get a window each.
fn open_from_system(app: &mut App, paths: Vec<PathBuf>) -> Task<Envelope> {
    // A minimized window is passed over: the file would load out of sight.
    let mut reusable = app
        .windows
        .iter()
        .filter(|(_, win)| {
            matches!(win.session, super::state::Session::Empty)
                && win.opening_since.is_none()
                && !win.minimized
        })
        .max_by_key(|(_, win)| win.focused)
        .map(|(&id, _)| id);
    let tasks: Vec<_> = paths
        .into_iter()
        .map(|path| match reusable.take() {
            Some(id) => {
                let open = Message::Open(super::OpenMessage::FileDropped(path));
                route(app, Envelope::Win(id, open)).chain(iced::window::gain_focus(id))
            }
            None => open_new_window(app, Some(path)),
        })
        .collect();
    Task::batch(tasks)
}

/// Handle a message for one window: auto-dismiss transient UI, then dispatch
/// to the component that owns it.
fn dispatch(win: &mut Window, shared: &mut Shared, message: Message) -> Task<Message> {
    let task = dispatch_one(win, shared, message);
    let gallery = crate::components::gallery::settle(win, shared);
    Task::batch([task, gallery])
}

fn dispatch_one(win: &mut Window, shared: &mut Shared, message: Message) -> Task<Message> {
    // Before the menus, so a shortcut that is turned off doesn't close one.
    let is_off = match message {
        Message::Favorites(_) => !crate::components::favorites::is_enabled(shared),
        Message::FolderPanel(_) => !crate::components::folder_panel::is_enabled(shared),
        _ => false,
    };
    if is_off {
        return Task::none();
    }

    let menu_was_open = win.open_menu.is_some() || win.context_menu_pos.is_some();
    // Auto-dismiss any open dropdown when the user interacts outside the menu,
    // but never on a background event like the minimize poll.
    if win.open_menu.is_some() && !is_menu_message(&message) && !is_background_message(&message) {
        win.open_menu = None;
    }

    // The toolbar switch acts when it is pressed, and the menu stays open for it.
    let switch_released = matches!(message, Message::Viewer(ViewerMessage::DragEnd))
        && std::mem::take(&mut win.context_menu_switch_held);
    if win.context_menu_pos.is_some()
        && !switch_released
        && !is_context_menu_message(&message)
        && !is_background_message(&message)
    {
        win.context_menu_pos = None;
    }

    // Escape dismisses one transient overlay in priority order: the modal, then
    // the zoom pop-up, then the help sheet. The open menus above are already
    // cleared by the auto-dismiss policy, and fullscreen (below these) is the
    // viewer's own exit, so it falls through to the viewer.
    if matches!(message, Message::Viewer(ViewerMessage::Escape)) {
        if win.modal.is_some() {
            win.modal = None;
            return Task::none();
        }
        if win.zoom_slider_open {
            win.zoom_slider_open = false;
            return Task::none();
        }
        if win.help_open {
            win.help_open = false;
            return Task::none();
        }
        if win.gallery_open() && menu_was_open {
            return Task::none();
        }
        if let Some(closed) = crate::components::gallery::escape(win, shared) {
            return closed;
        }
    }

    win.folder_panel.make_way_for(&message);

    // A modal dialog owns the keyboard: hotkey actions go inert so keys the
    // text input doesn't capture never navigate, delete, or nudge the video.
    // So does the folder panel.
    let keyboard_taken = win.modal.is_some() || win.folder_panel.holds_back(&message);
    if keyboard_taken && is_modal_blocked(&message) {
        return Task::none();
    }

    if win.gallery_open() && is_gallery_blocked(&message, win.menu_file().is_some()) {
        return Task::none();
    }

    if is_image_action(&message) {
        crate::components::favorites::keep_image(win);
    }

    match message {
        Message::Open(message) => open::update(win, shared, message),
        Message::Media(message) => media::update(win, shared, message),
        Message::Viewer(message) => crate::components::viewer::update(win, shared, message),
        Message::Toolbar(message) => crate::components::toolbar::update(win, shared, message),
        Message::NavSlider(message) => crate::components::nav_slider::update(win, shared, message),
        Message::Filmstrip(message) => crate::components::filmstrip::update(win, shared, message),
        Message::Favorites(message) => crate::components::favorites::update(win, shared, message),
        Message::FolderPanel(message) => {
            crate::components::folder_panel::update(win, shared, message)
        }
        Message::Gallery(message) => crate::components::gallery::update(win, shared, message),
        Message::Modal(message) => crate::components::modal::update(win, shared, message),
        Message::Settings(message) => crate::components::settings::update(win, shared, message),
        Message::ContextMenu(message) => {
            crate::components::context_menu::update(win, shared, message)
        }
        Message::VideoControls(message) => {
            crate::components::video_controls::update(win, shared, message)
        }
        Message::Window(message) => window::update(win, shared, message),
        Message::Toast(message) => crate::components::toasts::update(win, shared, message),
        Message::Anim(message) => media::update_anim(win, shared, message),
    }
}
/// Show a transient notification that dismisses itself after a few seconds.
pub(crate) fn push_toast(
    win: &mut Window,
    _shared: &mut Shared,
    kind: ToastKind,
    text: String,
) -> Task<Message> {
    let id = win.next_toast_id;
    win.next_toast_id += 1;
    win.toasts.push(Toast { id, kind, text });
    Task::perform(
        tokio::time::sleep(std::time::Duration::from_secs(4)),
        move |_| Message::Toast(ToastMessage::Dismiss(id)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{empty_app, into_app, viewing_app};
    use crate::app::{Modal, ViewerMessage};
    use crate::components::toasts::ToastKind;

    #[cfg(feature = "video")]
    fn start_playing_video(win: &mut Window) {
        let viewer = win.viewer_mut().unwrap();
        viewer.displayed_path = Some(viewer.nav.current().to_path_buf());
        let mut session = crate::video::VideoSession::open(
            viewer.nav.current().to_path_buf(),
            std::time::Duration::ZERO,
            1.0,
            false,
            false,
            false,
        );
        session.playing = true;
        viewer.video.session = Some(session);
        // Mid-fade, so one tick observably eases it.
        viewer.video.controls_opacity = 0.5;
    }

    #[cfg(feature = "video")]
    #[test]
    fn the_shared_tick_reaches_every_playing_window() {
        let (mut app, first) = into_app(viewing_app(&["a.mp4"], 0));
        start_playing_video(app.windows.get_mut(&first).unwrap());
        let mut extra = viewing_app(&["b.mp4"], 0).window;
        start_playing_video(&mut extra);
        app.windows.insert(extra.id, extra);

        let _ = update(&mut app, Envelope::VideoTick);
        for win in app.windows.values() {
            assert_ne!(win.viewer().unwrap().video.controls_opacity, 0.5);
        }
    }

    #[cfg(feature = "video")]
    #[test]
    fn the_shared_tick_skips_minimized_and_paused_windows() {
        let (mut app, id) = into_app(viewing_app(&["a.mp4"], 0));
        start_playing_video(app.windows.get_mut(&id).unwrap());
        let win = app.windows.get_mut(&id).unwrap();
        assert!(super::video_flow::drives_shared_tick(win));
        win.minimized = true;
        assert!(!super::video_flow::drives_shared_tick(win));
        win.minimized = false;
        win.viewer_mut()
            .unwrap()
            .video
            .session
            .as_mut()
            .unwrap()
            .playing = false;
        assert!(!super::video_flow::drives_shared_tick(win));

        let _ = update(&mut app, Envelope::VideoTick);
        assert_eq!(
            app.windows
                .values()
                .next()
                .unwrap()
                .viewer()
                .unwrap()
                .video
                .controls_opacity,
            0.5
        );
    }

    fn shared_gif() -> std::sync::Arc<crate::media::animation::AnimatedImage> {
        use crate::media::animation::{AnimatedImage, RawFrame};
        let frame = || RawFrame {
            left: 0,
            top: 0,
            width: 2,
            height: 2,
            pixels: vec![0u8; 16],
            dispose: gif::DisposalMethod::Keep,
            delay: std::time::Duration::from_millis(100),
        };
        std::sync::Arc::new(AnimatedImage {
            width: 2,
            height: 2,
            frames: vec![frame(), frame()],
            thumbnail: None,
        })
    }

    /// Lease the pending still entry for `path` into the app's window `id`,
    /// the state a window holds while another window's decode is in flight.
    fn lease_pending(app: &mut App, id: iced::window::Id, path: &str) {
        use crate::media::pipeline::Source;
        use crate::media::store::{ImageKey, Tier};
        let key = ImageKey::new(&Source::Fs, std::path::Path::new(path));
        let (lease, _) = app
            .shared
            .store
            .request(key, path.into(), Source::Fs, Tier::Full);
        let win = app.windows.get_mut(&id).unwrap();
        win.viewer_mut().unwrap().cache.insert(path.into(), lease);
    }

    fn anim_decoded(path: &str) -> Message {
        use crate::media::pipeline::Source;
        use crate::media::store::ImageKey;
        Message::Media(media::Message::AnimDecoded {
            key: ImageKey::new(&Source::Fs, std::path::Path::new(path)),
            path: path.into(),
            anim: shared_gif(),
            decode_time: std::time::Duration::from_millis(1),
            thumb: None,
        })
    }

    #[test]
    fn a_discovered_animation_starts_in_every_waiting_window() {
        let (mut app, id_a) = into_app(viewing_app(&["a.gif"], 0));
        let b = viewing_app(&["a.gif"], 0);
        let id_b = b.window.id;
        app.windows.insert(id_b, b.window);
        lease_pending(&mut app, id_a, "a.gif");
        lease_pending(&mut app, id_b, "a.gif");

        // The decode lands in window A. B was only waiting on the shared
        // entry, which the discovery abandons, so the sweep must start B
        // from the registered frames.
        let _ = route(&mut app, Envelope::Win(id_a, anim_decoded("a.gif")));

        for id in [id_a, id_b] {
            let v = app.windows[&id].viewer().unwrap();
            assert!(
                v.anim_player.has_cached(std::path::Path::new("a.gif")),
                "both windows lease the shared frames"
            );
            assert!(
                !v.cache.contains_key(std::path::Path::new("a.gif")),
                "the inert still lease is gone"
            );
        }
    }

    #[test]
    fn an_animation_another_window_plays_is_prefetched_without_a_decode() {
        let gif = std::path::Path::new("b.gif");
        let (mut app, playing) = into_app(viewing_app(&["b.gif"], 0));
        lease_pending(&mut app, playing, "b.gif");
        let _ = route(&mut app, Envelope::Win(playing, anim_decoded("b.gif")));

        let mut other = viewing_app(&["a.png", "b.gif"], 0).window;
        let (id, view) = (other.id, other.viewport_size);
        let viewer = other.viewer_mut().unwrap();
        let vram = Default::default();
        let _ = fire_prefetch(id, &mut app.shared, viewer, 1, view, vram);
        assert!(viewer.anim_player.has_cached(gif));
        assert!(!viewer.in_flight.contains(gif));
    }

    #[test]
    fn a_shared_upload_promotes_every_waiting_window() {
        use crate::media::pipeline::Source;
        use crate::media::store::{ImageKey, RamImage, Tier};
        use iced::widget::image::Handle;

        let (mut app, id_a) = into_app(viewing_app(&["a.png"], 0));
        let b = viewing_app(&["a.png"], 0);
        let id_b = b.window.id;
        app.windows.insert(id_b, b.window);
        lease_pending(&mut app, id_a, "a.png");
        lease_pending(&mut app, id_b, "a.png");

        // The decode and its upload land in window A. B joined the pending
        // entry, emitted no job of its own, and gets no message: the sweep
        // is its only signal.
        let key = ImageKey::new(&Source::Fs, std::path::Path::new("a.png"));
        let decoded = Message::Media(media::Message::Decoded {
            key: key.clone(),
            path: "a.png".into(),
            ram: Box::new(RamImage {
                handle: Handle::from_rgba(2, 2, vec![0u8; 16]),
                original_size: (2, 2),
                decode_time: None,
            }),
            thumb: None,
        });
        let _ = route(&mut app, Envelope::Win(id_a, decoded));
        let ready = Message::Media(media::Message::TextureReady {
            key,
            tier: Tier::Full,
            texture: crate::ui::image_surface::test_keepalive(),
        });
        let _ = route(&mut app, Envelope::Win(id_a, ready));

        for id in [id_a, id_b] {
            let v = app.windows[&id].viewer().unwrap();
            assert!(
                matches!(v.displayed, crate::app::state::DisplayedImage::Full { .. }),
                "both windows leave the blur once the shared texture lands"
            );
        }
    }

    #[test]
    fn an_orphaned_animation_lands_in_a_waiting_window() {
        let (mut app, id) = into_app(viewing_app(&["a.gif"], 0));
        lease_pending(&mut app, id, "a.gif");

        // The window that fired the decode closed before it landed.
        let ghost = iced::window::Id::unique();
        let _ = route(&mut app, Envelope::Win(ghost, anim_decoded("a.gif")));

        let v = app.windows[&id].viewer().unwrap();
        assert!(
            v.anim_player.has_cached(std::path::Path::new("a.gif")),
            "the surviving window adopts the frames instead of losing them"
        );
        assert!(!v.cache.contains_key(std::path::Path::new("a.gif")));
    }

    // push_toast schedules its auto-dismiss with a tokio timer, which needs
    // a runtime in scope even though the returned Task is dropped here.
    #[tokio::test]
    async fn push_toast_appends_and_increments_the_id() {
        let mut app = empty_app();
        let _ = push_toast(
            &mut app.window,
            &mut app.shared,
            ToastKind::Info,
            "hello".into(),
        );
        assert_eq!(app.window.toasts.len(), 1);
        assert_eq!(app.window.toasts[0].text, "hello");
        assert_eq!(app.window.next_toast_id, 1);
        let _ = push_toast(
            &mut app.window,
            &mut app.shared,
            ToastKind::Error,
            "oops".into(),
        );
        assert_eq!(app.window.next_toast_id, 2);
        assert_ne!(app.window.toasts[0].id, app.window.toasts[1].id);
    }

    #[test]
    fn a_cache_miss_defers_navigation_instead_of_dropping_it() {
        let (mut app, id) = into_app(viewing_app(&["a.png", "b.png"], 0));
        let _ = update(
            &mut app,
            Envelope::Win(id, Message::Viewer(ViewerMessage::Next)),
        );
        // b.png is not cached, so the move is held, not lost: the screen
        // must never go empty during navigation.
        assert!(app.windows[&id].viewer().unwrap().pending_nav.is_some());
    }

    #[test]
    fn a_modal_makes_viewer_navigation_inert() {
        let mut t = viewing_app(&["a.png", "b.png"], 0);
        t.window.modal = Some(Modal::Settings);
        let (mut app, id) = into_app(t);
        let _ = update(
            &mut app,
            Envelope::Win(id, Message::Viewer(ViewerMessage::Next)),
        );
        assert!(app.windows[&id].viewer().unwrap().pending_nav.is_none());
    }

    // The Escape overlay-dismissal priority chain is cross-cutting UI policy, so
    // it lives in dispatch beside the menu auto-dismiss. These drive it through
    // the app update, the way a real Escape arrives.
    fn escape(app: &mut App, id: iced::window::Id) {
        let _ = update(
            app,
            Envelope::Win(id, Message::Viewer(ViewerMessage::Escape)),
        );
    }

    #[test]
    fn escape_dismisses_the_modal_before_anything_else() {
        let (mut app, id) = into_app(empty_app());
        {
            let win = app.windows.get_mut(&id).unwrap();
            win.modal = Some(Modal::Settings);
            win.help_open = true;
        }
        escape(&mut app, id);
        assert!(app.windows[&id].modal.is_none());
        // Help is left for the next Escape.
        assert!(app.windows[&id].help_open);
    }

    #[test]
    fn escape_dismisses_the_zoom_slider_when_no_modal_is_open() {
        let (mut app, id) = into_app(empty_app());
        app.windows.get_mut(&id).unwrap().zoom_slider_open = true;
        escape(&mut app, id);
        assert!(!app.windows[&id].zoom_slider_open);
    }

    #[test]
    fn escape_dismisses_help_after_the_modal_and_zoom_slider() {
        let (mut app, id) = into_app(empty_app());
        app.windows.get_mut(&id).unwrap().help_open = true;
        escape(&mut app, id);
        assert!(!app.windows[&id].help_open);
    }

    #[test]
    fn escape_clears_menus_when_nothing_else_is_open() {
        let (mut app, id) = into_app(empty_app());
        app.windows.get_mut(&id).unwrap().context_menu_pos = Some(iced::Point::ORIGIN);
        escape(&mut app, id);
        assert!(app.windows[&id].context_menu_pos.is_none());
    }

    #[test]
    fn a_store_completion_survives_its_window_closing() {
        use crate::media::store::{ImageKey, RamImage, Tier};

        let (mut app, id) = into_app(viewing_app(&["a.png"], 0));
        let source = crate::media::pipeline::Source::Fs;
        let key = ImageKey::new(&source, std::path::Path::new("a.png"));
        // Another window still leases the image while the closing window's
        // upload is in flight (pending is set).
        let (lease, _) = app
            .shared
            .store
            .request(key.clone(), "a.png".into(), source, Tier::Full);
        let _ = app.shared.store.on_decoded(
            key.clone(),
            RamImage {
                handle: iced::widget::image::Handle::from_rgba(2, 2, vec![0u8; 16]),
                original_size: (2, 2),
                decode_time: None,
            },
        );

        // The upload's window closes before its completion processes.
        let closed = app.windows.remove(&id).unwrap();
        let _ = update(
            &mut app,
            Envelope::Win(
                id,
                Message::Media(media::Message::TextureReady {
                    key: key.clone(),
                    tier: Tier::Full,
                    texture: crate::ui::image_surface::test_keepalive(),
                }),
            ),
        );

        // The completion reached the shared store anyway: the survivor's
        // lease reads the texture and the entry is not wedged pending.
        assert!(lease.texture().is_some());
        assert_eq!(app.shared.store.tier(&key), Tier::Full);
        drop(closed);
    }

    #[test]
    fn a_bare_relaunch_opens_an_empty_window() {
        let (mut app, id) = into_app(empty_app());
        let _ = update(&mut app, Envelope::Forwarded(None));
        assert_eq!(app.windows.len(), 2);
        let new_id = app.windows.keys().find(|k| **k != id).copied().unwrap();
        let win = &app.windows[&new_id];
        assert!(matches!(win.session, crate::app::state::Session::Empty));
        // No path to load, so it shows the drop prompt, not the opening spinner.
        assert!(win.opening_since.is_none());
    }

    /// Two windows on file 500 of 1000 with the shared strip hidden and both
    /// models at the start, returning the ids of each.
    fn two_windows_without_a_strip() -> (App, iced::window::Id, iced::window::Id) {
        let names: Vec<String> = (0..1000).map(|i| format!("{i:04}.png")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut app, first) = into_app(viewing_app(&refs, 500));
        let second = viewing_app(&refs, 500).window;
        let second_id = second.id;
        app.windows.insert(second_id, second);
        app.shared.config.standard.chrome.filmstrip = false;
        (app, first, second_id)
    }

    fn strip_offsets(app: &App, ids: [iced::window::Id; 2]) -> [f32; 2] {
        ids.map(|id| app.windows[&id].viewer().unwrap().filmstrip_scroll_x)
    }

    #[tokio::test]
    async fn showing_the_filmstrip_positions_it_in_every_window() {
        let (mut app, first, second) = two_windows_without_a_strip();
        let expected = crate::components::filmstrip::open_offset(500, 800.0, 1000);
        assert!(expected > 0.0);
        let toggle = Message::Toolbar(crate::components::toolbar::Message::ToggleFilmstrip);
        let _ = route(&mut app, Envelope::Win(first, toggle));
        assert_eq!(strip_offsets(&app, [first, second]), [expected; 2]);
    }

    #[tokio::test]
    async fn a_config_reload_that_shows_the_filmstrip_positions_it() {
        let (mut app, first, second) = two_windows_without_a_strip();
        let expected = crate::components::filmstrip::open_offset(500, 800.0, 1000);
        let mut config = app.shared.config.clone();
        config.standard.chrome.filmstrip = true;
        let _ = route(&mut app, Envelope::ConfigReloaded(Box::new(config)));
        assert_eq!(strip_offsets(&app, [first, second]), [expected; 2]);
    }

    #[tokio::test]
    async fn a_config_reload_leaves_a_visible_filmstrip_alone() {
        let (mut app, first, second) = two_windows_without_a_strip();
        app.shared.config.standard.chrome.filmstrip = true;
        for id in [first, second] {
            let win = app.windows.get_mut(&id).unwrap();
            win.viewer_mut().unwrap().filmstrip_scroll_x = 5000.0;
        }
        let mut config = app.shared.config.clone();
        config.standard.chrome.footer = !config.standard.chrome.footer;
        let _ = route(&mut app, Envelope::ConfigReloaded(Box::new(config)));
        assert_eq!(strip_offsets(&app, [first, second]), [5000.0; 2]);
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn clearing_the_saved_thumbs_reaches_every_window() {
        let (mut app, first, second) = two_windows_without_a_strip();
        for win in app.windows.values_mut() {
            let prepared = &mut win.viewer_mut().unwrap().prepared_thumbs;
            prepared.insert("0000.png".into());
        }
        // The window that asked may be closed by now.
        app.windows.remove(&first);
        let cleared = crate::app::SettingsMessage::DiskThumbsCleared;
        let _ = route(&mut app, Envelope::Win(first, Message::Settings(cleared)));
        let viewer = app.windows[&second].viewer().unwrap();
        assert!(viewer.prepared_thumbs.is_empty());
    }

    #[test]
    fn a_config_reload_applies_new_settings_across_windows() {
        use crate::config::ThemeChoice;
        let (mut app, _id) = into_app(viewing_app(&["a.png"], 0));
        let mut edited = app.shared.config.clone();
        edited.standard.display.theme = ThemeChoice::Light;
        edited.standard.browsing.prefetch_depth = 7;

        let _ = update(&mut app, Envelope::ConfigReloaded(Box::new(edited)));

        assert_eq!(app.shared.config.standard.display.theme, ThemeChoice::Light);
        assert_eq!(app.shared.config.standard.browsing.prefetch_depth, 7);
    }

    #[test]
    fn a_system_open_reuses_an_untouched_empty_window() {
        let (mut app, id) = into_app(empty_app());
        let _ = update(&mut app, Envelope::SystemOpen(vec!["a.png".into()]));
        assert_eq!(app.windows.len(), 1);
        assert!(app.windows[&id].opening_since.is_some());
    }

    #[test]
    fn a_system_open_gives_every_further_file_its_own_window() {
        let (mut app, _) = into_app(empty_app());
        let files = vec!["a.png".into(), "b.png".into(), "c.png".into()];
        let _ = update(&mut app, Envelope::SystemOpen(files));
        assert_eq!(app.windows.len(), 3);
        assert!(app.windows.values().all(|w| w.opening_since.is_some()));
    }

    #[test]
    fn a_system_open_leaves_busy_windows_alone() {
        // One window shows an image, one is still opening a file, and one sits
        // empty in the Dock, where the opened file would go unseen.
        let (mut app, viewing) = into_app(viewing_app(&["a.png"], 0));
        let mut opening = empty_app().window;
        let started = iced::time::Instant::now();
        opening.opening_since = Some(started);
        let opening_id = opening.id;
        let mut minimized = empty_app().window;
        minimized.minimized = true;
        let minimized_id = minimized.id;
        app.windows.insert(opening_id, opening);
        app.windows.insert(minimized_id, minimized);

        let _ = update(&mut app, Envelope::SystemOpen(vec!["b.png".into()]));

        assert_eq!(app.windows.len(), 4);
        assert!(app.windows[&viewing].opening_since.is_none());
        assert_eq!(app.windows[&opening_id].opening_since, Some(started));
        assert!(app.windows[&minimized_id].opening_since.is_none());
    }

    #[test]
    fn a_forwarded_path_opens_a_loading_window() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("photo.png");
        std::fs::write(&file, b"").unwrap();
        let (mut app, id) = into_app(empty_app());
        let _ = update(&mut app, Envelope::Forwarded(Some(file)));
        assert_eq!(app.windows.len(), 2);
        let new_id = app.windows.keys().find(|k| **k != id).copied().unwrap();
        assert!(app.windows[&new_id].opening_since.is_some());
    }

    #[test]
    fn new_windows_take_the_saved_size_not_the_open_window() {
        let (mut app, id) = into_app(empty_app());
        // The open window is large (e.g. it was maximized) but the saved size
        // is smaller. A new window uses the saved size, never copies the big one.
        app.windows.get_mut(&id).unwrap().window_size = iced::Size::new(3000.0, 2000.0);
        app.shared.config.managed.window.width = 800.0;
        app.shared.config.managed.window.height = 600.0;
        let _ = update(&mut app, Envelope::Forwarded(None));
        let new_id = app.windows.keys().find(|k| **k != id).copied().unwrap();
        assert_eq!(
            app.windows[&new_id].window_size,
            iced::Size::new(800.0, 600.0)
        );
    }

    #[cfg(windows)]
    #[test]
    fn explorer_only_changes_skip_archives_but_manual_changes_still_sort_them() {
        use crate::app::test_support::viewing_app;
        use crate::media::pipeline::Source;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("images.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("a.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.finish().unwrap();
        let index = std::sync::Arc::new(crate::media::archive::ArchiveIndex::open(&path).unwrap());
        let mut archive = viewing_app(&["a.png"], 0);
        archive.viewer_mut().unwrap().source = Source::Archive(index);
        let (mut app, archive_id) = into_app(archive);
        let fs = viewing_app(&["folder/a.png"], 0).window;
        let fs_id = fs.id;
        app.windows.insert(fs_id, fs);

        // Exercise both the initiating archive and the broadcast recipient.
        for origin in [archive_id, fs_id] {
            let _ = route(
                &mut app,
                Envelope::Win(
                    origin,
                    Message::Toolbar(crate::app::ToolbarMessage::ToggleExplorerSort),
                ),
            );
            assert_eq!(
                app.windows[&archive_id]
                    .viewer()
                    .unwrap()
                    .sort_request
                    .get(),
                0
            );
            assert_ne!(app.windows[&fs_id].viewer().unwrap().sort_request.get(), 0);
        }
        let mut config = app.shared.config.clone();
        config.standard.display.explorer_sort = true;
        let _ = apply_config(&mut app, config);
        assert_eq!(
            app.windows[&archive_id]
                .viewer()
                .unwrap()
                .sort_request
                .get(),
            0
        );

        let mut config = app.shared.config.clone();
        config.standard.display.explorer_sort = false;
        config.standard.display.sort_desc = true;
        let _ = apply_config(&mut app, config);
        let manual_request = app.windows[&archive_id]
            .viewer()
            .unwrap()
            .sort_request
            .get();
        assert_ne!(manual_request, 0);
        let _ = route(
            &mut app,
            Envelope::Win(
                fs_id,
                Message::Toolbar(crate::app::ToolbarMessage::ToggleExplorerSort),
            ),
        );
        assert_eq!(
            app.windows[&archive_id]
                .viewer()
                .unwrap()
                .sort_request
                .get(),
            manual_request
        );
        assert!(!app.windows[&archive_id].viewer().unwrap().sort_again.get());
    }

    #[test]
    fn sort_changes_schedule_every_window() {
        use crate::app::test_support::viewing_app;
        let (mut app, id) = into_app(viewing_app(&["a.png", "b.png"], 0));
        let other = viewing_app(&["c.png", "d.png"], 0).window;
        let other_id = other.id;
        app.windows.insert(other_id, other);
        let _ = route(
            &mut app,
            Envelope::Win(
                id,
                Message::Toolbar(crate::app::ToolbarMessage::ToggleSortDirection),
            ),
        );
        assert!(app.shared.config.standard.display.sort_desc);
        for win in app.windows.values() {
            assert_ne!(win.viewer().unwrap().sort_request.get(), 0);
        }
        #[cfg(windows)]
        {
            let before = app.windows[&other_id].viewer().unwrap().sort_request.get();
            let _ = route(
                &mut app,
                Envelope::Win(
                    id,
                    Message::Toolbar(crate::app::ToolbarMessage::ToggleExplorerSort),
                ),
            );
            assert!(app.shared.config.standard.display.explorer_sort);
            assert_ne!(
                app.windows[&other_id].viewer().unwrap().sort_request.get(),
                before
            );
            assert!(!app.windows[&other_id].viewer().unwrap().sort_again.get());
        }
    }
}
