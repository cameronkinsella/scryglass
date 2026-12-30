//! Boot: build the initial application state and start any startup work.

use std::collections::HashMap;
use std::path::PathBuf;

use iced::{Point, Size, Task, window};

use crate::components::toasts::ToastKind;
use crate::config::{AppConfig, ConfigLoad};
use crate::i18n::fl;
use crate::media::cache::ImageCache;
use crate::media::disk_thumbs::DiskThumbs;
use crate::media::pipeline::Pipeline;

use super::state::Session;
use super::{App, Envelope, Shared, Window, recalc_viewport, update};

/// Boot function: builds the shared state and opens the first window. Called
/// once by the daemon.
///
/// If a file or directory path was passed on the command line (e.g. via
/// "Open with…" in a file manager), opening it starts immediately.
pub fn boot(
    initial_path: Option<PathBuf>,
    #[cfg(windows)] explorer_source: Option<isize>,
) -> (App, Task<Envelope>) {
    let (config, config_load) = AppConfig::load_reporting();
    let disk_thumbs = DiskThumbs::create(config.standard.browsing.disk_thumbs);

    // Startup housekeeping for the persistent thumbnail store: expire
    // long-unused entries and trim to the size cap. Local cache metadata
    // only. Source files (and sleeping drives) are never touched.
    let housekeeping = match disk_thumbs.clone() {
        Some(disk) => Task::future(async move {
            let _ = tokio::task::spawn_blocking(move || disk.tidy()).await;
        })
        .discard(),
        None => Task::none(),
    };
    // Sweep video extractions orphaned by a crash or hard kill.
    let video_cleanup = Task::future(async {
        let _ = tokio::task::spawn_blocking(crate::video::clean_extraction_dir).await;
    })
    .discard();

    let pipeline = Pipeline::new(disk_thumbs);
    update::adopt_runtime_config(&pipeline, &config);
    let favorites = crate::components::favorites::Favorites::new(&config);

    let thumbs = ImageCache::new(config.advanced.resource.thumbnail_budget());
    let mut shared = Shared {
        config,
        pipeline,
        store: crate::media::store::Store::default(),
        anim_store: crate::media::store::Store::default(),
        thumbs,
        favorites,
        #[cfg(feature = "gallery")]
        gallery: crate::components::gallery::Store::default(),
        disk_cache_size: None,
        associations_registered: crate::platform::file_associations_registered(),
        #[cfg(feature = "update-check")]
        update_status: None,
        copies: Default::default(),
        #[cfg(target_os = "windows")]
        working_set: crate::app::WorkingSet::default(),
    };

    let (id, opened) = window::open(window_settings(&shared.config));
    let mut win = new_window(id, &shared.config);
    #[cfg(windows)]
    {
        win.explorer_source = explorer_source;
    }
    recalc_viewport(&mut win, &shared);

    // A malformed config is kept aside and the app runs on defaults, with a
    // warning, instead of silently overwriting the user's edits on next save.
    let config_toast = match config_load {
        ConfigLoad::Malformed => {
            AppConfig::backup_malformed();
            Envelope::wrap(
                id,
                update::push_toast(
                    &mut win,
                    &mut shared,
                    ToastKind::Error,
                    fl!("config-unparsable"),
                ),
            )
        }
        ConfigLoad::Ok | ConfigLoad::Missing => Task::none(),
    };

    // A portable `data/` folder that can't be written falls back to the system
    // dirs. Say so, since the user expected settings to live beside the app.
    let portable_toast = if matches!(
        crate::config::data_dir(),
        crate::config::DataDir::PortableReadOnly
    ) {
        Envelope::wrap(
            id,
            update::push_toast(
                &mut win,
                &mut shared,
                ToastKind::Error,
                fl!("data-folder-read-only"),
            ),
        )
    } else {
        Task::none()
    };

    // Even checking whether a CLI path exists can wake a slow/network drive.
    // Let the window open with its spinner while that check runs off-thread.
    let open = match initial_path {
        Some(path) => {
            let opening_since = iced::time::Instant::now();
            win.opening_since = Some(opening_since);
            Envelope::wrap(
                id,
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            initial_open_path(Some(path))
                                .expect("a path was supplied")
                                .map_err(|path| {
                                    fl!("error-no-such-path", path = path.display().to_string())
                                })
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|result| result)
                    },
                    move |result| {
                        super::Message::Open(super::OpenMessage::OpenCompleted {
                            opening_since,
                            result: Box::new(match result {
                                Ok(path) => super::OpenMessage::FileDialogResult(Some(path)),
                                Err(error) => super::OpenMessage::DirectoryScanned(
                                    PathBuf::new(),
                                    false,
                                    Err(error),
                                ),
                            }),
                        })
                    },
                ),
            )
        }
        None => Task::none(),
    };

    let mut windows = HashMap::new();
    windows.insert(id, win);
    let app = App { shared, windows };
    (
        app,
        Task::batch([
            housekeeping,
            video_cleanup,
            opened.map(Envelope::Opened),
            open,
            config_toast,
            portable_toast,
        ]),
    )
}

/// A fresh empty window state for window `id`, seeded from the saved geometry.
pub(crate) fn new_window(id: window::Id, config: &AppConfig) -> Window {
    let size = Size::new(config.managed.window.width, config.managed.window.height);
    let window_pos = match (config.managed.window.x, config.managed.window.y) {
        (Some(x), Some(y)) => Point::new(x, y),
        _ => Point::ORIGIN,
    };
    Window {
        id,
        session: Session::Empty,
        open_menu: None,
        viewport_size: size,
        chrome_pad: iced::Size::ZERO,
        image_area_origin: iced::Point::ORIGIN,
        last_cursor_pos: Point::ORIGIN,
        tile_epoch: 0,
        window_size: size,
        window_pos,
        maximized: config.managed.window.maximized,
        restored_size: size,
        restored_pos: window_pos,
        context_menu_pos: None,
        context_menu_file: None,
        context_menu_switch_held: false,
        modifiers: iced::keyboard::Modifiers::default(),
        zoom_slider_open: false,
        fullscreen: config.managed.window.fullscreen,
        // Born focused: opening a window is user-initiated, and even when the
        // OS leaves it in the background (launched from a terminal that keeps
        // focus), decaying while the user first looks at it is worse than
        // retaining until the first real focus cycle corrects the state.
        focused: true,
        probe_generation: 0,
        decay_generation: 0,
        minimized: false,
        video_resumes_on_restore: false,
        video_waits: false,
        help_open: false,
        folder_panel: Default::default(),
        modal: None,
        opening_since: None,
        #[cfg(windows)]
        explorer_source: None,
        #[cfg(feature = "favorites")]
        favorites_opening: None,
        toasts: Vec::new(),
        next_toast_id: 0,
    }
}

/// Settings for a newly opened viewer window: the saved size and position (the
/// OS places it when there is no saved position yet).
pub(crate) fn window_settings(config: &AppConfig) -> window::Settings {
    let position = match (config.managed.window.x, config.managed.window.y) {
        (Some(x), Some(y)) => window::Position::Specific(Point::new(x, y)),
        _ => window::Position::Default,
    };
    window::Settings {
        size: Size::new(config.managed.window.width, config.managed.window.height),
        position,
        min_size: Some(Size::new(480.0, 420.0)),
        icon: window_icon(),
        // A pending maximize/fullscreen replay opens hidden, so the windowed
        // frame never flashes. The replay's mode change reveals it in place.
        // Windows always opens hidden, to cloak the window before it shows.
        visible: !(cfg!(windows)
            || config.managed.window.maximized
            || config.managed.window.fullscreen),
        // Close requests route through update() so config saves first.
        exit_on_close_request: false,
        ..Default::default()
    }
}

/// Replay a saved maximized/fullscreen state onto a freshly opened window, in
/// order, so the OS rebuilds the same restore stack: exit fullscreen to
/// maximized, then to the restored windowed geometry. Such a window opened
/// hidden, and the final mode change is what reveals it. On Windows every
/// window comes through here hidden, and stays cloaked until it is at its final
/// size and `background` covers the white it starts with. Showing a window gives
/// it the focus, which goes back to `focus_back` if given.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn replay_window_state(
    id: window::Id,
    maximized: bool,
    fullscreen: bool,
    background: iced::Color,
    focus_back: Option<window::Id>,
) -> Task<Envelope> {
    let mut task = Task::none();
    #[cfg(windows)]
    let fill = move |window: &dyn window::Window| {
        crate::platform::cloak::fill(window, background);
    };
    #[cfg(windows)]
    {
        task = task.chain(window::run(id, crate::platform::cloak::cloak).discard());
    }
    if maximized {
        task = task.chain(window::maximize(id, true));
    }
    if fullscreen {
        // Going fullscreen resizes the shown window, and Windows can still show
        // the old size for a frame, so paint that one too.
        #[cfg(windows)]
        {
            task = task
                .chain(window::set_mode(id, window::Mode::Windowed))
                .chain(window::run(id, fill).discard());
        }
        task = task.chain(window::set_mode(id, window::Mode::Fullscreen));
    } else if maximized || cfg!(windows) {
        // The bare reveal paints nothing until some event arrives (a parked
        // occluded present has no wake-up). Focus forces the first frame.
        task = task
            .chain(window::set_mode(id, window::Mode::Windowed))
            .chain(window::gain_focus(id));
    }
    if let Some(focus_back) = focus_back {
        task = task.chain(window::gain_focus(focus_back));
    }
    #[cfg(windows)]
    {
        task = task
            .chain(window::run(id, fill).discard())
            .chain(window::run(id, crate::platform::cloak::uncloak).discard());
    }
    task
}

/// Decode the embedded window icon with the image crate. (iced's
/// encoded-bytes icon API needs its codec feature, which is off.)
fn window_icon() -> Option<window::Icon> {
    let img = image::load_from_memory(include_bytes!("../../assets/icon.png"))
        .ok()?
        .into_rgba8();
    let (w, h) = img.dimensions();
    window::icon::from_rgba(img.into_raw(), w, h).ok()
}

/// The CLI path, classified: `Ok` points to an existing file or directory and
/// opens, `Err` points nowhere and boot surfaces it as an error toast.
fn initial_open_path(path: Option<PathBuf>) -> Option<Result<PathBuf, PathBuf>> {
    let path = path?;
    if path.is_file() || path.is_dir() {
        Some(Ok(path))
    } else {
        Some(Err(path))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn a_pending_replay_opens_hidden() {
        let mut config = AppConfig::default();
        // Windows opens every window hidden, to cloak it first.
        assert_eq!(window_settings(&config).visible, !cfg!(windows));

        config.managed.window.fullscreen = true;
        assert!(!window_settings(&config).visible);

        config.managed.window.fullscreen = false;
        config.managed.window.maximized = true;
        assert!(!window_settings(&config).visible);
    }

    #[test]
    fn initial_open_path_returns_existing_file() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("photo.png");
        fs::write(&file, b"").unwrap();
        assert_eq!(initial_open_path(Some(file.clone())), Some(Ok(file)));
    }

    #[test]
    fn initial_open_path_returns_existing_directory() {
        let dir = TempDir::new().unwrap();
        assert_eq!(
            initial_open_path(Some(dir.path().to_path_buf())),
            Some(Ok(dir.path().to_path_buf()))
        );
    }

    // A missing path is classified, not dropped, so boot can toast about it.
    #[test]
    fn initial_open_path_rejects_missing_path() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("nope.png");
        assert_eq!(initial_open_path(Some(missing.clone())), Some(Err(missing)));
    }

    #[test]
    fn initial_open_path_without_path_returns_none() {
        assert_eq!(initial_open_path(None), None);
    }
}
