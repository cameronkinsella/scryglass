//! Subscriptions: translate runtime events (keyboard, mouse, file drops,
//! window) into messages, and drive the timers for animation and video frame
//! pacing.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use iced::futures::{SinkExt, Stream};
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::{Event, Subscription, event, keyboard, mouse, window};

use super::folder_watch::{Changes, FolderWatch};
use crate::anim::AnimMessage;
use std::sync::Arc;

use super::shortcuts;
use super::{
    App, Envelope, MediaMessage, Message, OpenMessage, VideoMessage, ViewerMessage, Window,
    WindowMessage,
};

/// Daemon subscription: per-window input events and timers, plus window
/// open/close. Each window's events and ticks are tagged with its id.
pub fn subscription(app: &App) -> Subscription<Envelope> {
    let mut subs = vec![
        event::listen_with(|event, status, id| {
            handle_event(event, status, id).map(move |message| Envelope::Win(id, message))
        }),
        // Close requests route through update() so config saves first.
        iced::window::close_requests()
            .map(|id| Envelope::Win(id, Message::Window(WindowMessage::CloseRequested(id)))),
        // A closed window's state is dropped. The app exits with the last one.
        iced::window::close_events().map(Envelope::Closed),
        // Files forwarded by a second launch open as new windows.
        ipc_forwards(),
        // Apply hand-edits to config.toml live, across all windows.
        config_watch(),
    ];

    // Files opened from Finder.
    #[cfg(target_os = "macos")]
    subs.push(Subscription::run(system_open_stream));

    let mut drives_video = false;
    let minimized_video_pause = app.shared.config.advanced.resource.minimized.video.pause;
    for (&id, win) in &app.windows {
        drives_video = drives_video || crate::app::update::video_flow::drives_shared_tick(win);
        for sub in window_subscriptions(id, win, minimized_video_pause) {
            // Subscription::map requires a non-capturing closure, so carry the
            // window id through `with` instead of capturing it.
            subs.push(sub.with(id).map(|(id, message)| Envelope::Win(id, message)));
        }
    }

    // One 120Hz tick, above any common video frame rate, paces every
    // playing window. Per-window timers stack the message rate and
    // starve the rearmost window's paints.
    // TODO: pace on each window's measured vsync once a redraw can scope to one window.
    if drives_video {
        // 8_333us is 1/120s.
        subs.push(iced::time::every(Duration::from_micros(8_333)).map(|_| Envelope::VideoTick));
    }

    Subscription::batch(subs)
}

/// A long-lived subscription that yields the file paths later launches forward
/// to this (primary) instance, each to open as a new window.
fn ipc_forwards() -> Subscription<Envelope> {
    Subscription::run(forward_stream)
}

fn forward_stream() -> impl Stream<Item = Envelope> {
    iced::stream::channel(
        4,
        |mut output: iced::futures::channel::mpsc::Sender<Envelope>| async move {
            if let Some(mut rx) = crate::ipc::take_forwards() {
                while let Some(forwarded) = rx.recv().await {
                    if output.send(Envelope::Forwarded(forwarded)).await.is_err() {
                        return;
                    }
                }
            }
            // Not the primary instance (or already taken): nothing to forward.
            std::future::pending::<()>().await;
        },
    )
}

/// The files Finder hands this process, one message per open.
#[cfg(target_os = "macos")]
fn system_open_stream() -> impl Stream<Item = Envelope> {
    iced::stream::channel(
        4,
        |mut output: iced::futures::channel::mpsc::Sender<Envelope>| async move {
            if let Some(mut rx) = crate::platform::macos_open::take_opens() {
                while let Some(paths) = rx.recv().await {
                    if output.send(Envelope::SystemOpen(paths)).await.is_err() {
                        return;
                    }
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

/// The timer and watch subscriptions for one window. Untagged. The caller
/// wraps each with the window's id. `minimized_video_pause` is the configured
/// pause-on-minimize policy: opting out keeps a minimized video ticking.
fn window_subscriptions(
    _id: window::Id,
    win: &Window,
    minimized_video_pause: bool,
) -> Vec<Subscription<Message>> {
    let mut subs = Vec::new();

    // iced has no minimize event, so focus changes drive minimize/restore
    // detection directly (see the Focused handler). This slow fallback only
    // covers a minimize that happens while the window is already unfocused, for
    // which no event fires. A focused window can't be minimized, so it never
    // polls. Empty windows poll too: a stale flag on one would block the
    // all-minimized working-set trim for the whole app.
    if !win.focused {
        subs.push(
            iced::time::every(Duration::from_secs(1))
                .map(|_| Message::Window(WindowMessage::CheckMinimize)),
        );
    }

    if let Some(viewer) = win.viewer() {
        // It covers the image, so nothing behind it has to move.
        let gallery = viewer.gallery.as_ref().filter(|gallery| gallery.open);
        if viewer.pending_since.is_none()
            && !win.minimized
            && gallery.is_none()
            && viewer.anim_player.is_animating()
            && let Some(delay) = viewer.anim_player.current_delay()
        {
            subs.push(iced::time::every(delay).map(|_| Message::Anim(AnimMessage::Tick)));
        }

        // A playing window is paced by the app-level shared tick. A paused
        // session drives no ticks, except a slow timer that keeps the
        // control fade moving and drains any late frame, but only while
        // such work remains, so a paused background window rests.
        if let Some(session) = viewer.video.session.as_ref() {
            if win.minimized {
                // With pause = false the session keeps playing while
                // minimized. The slow timer keeps poll() alive (feeding the
                // audio watchdog) and drains frames while nothing shows.
                if session.playing && !minimized_video_pause {
                    subs.push(
                        iced::time::every(Duration::from_millis(33))
                            .map(|_| Message::VideoControls(VideoMessage::Tick)),
                    );
                }
            } else if !session.playing
                && paused_video_needs_tick(
                    viewer.video.controls_opacity,
                    viewer.video.seek_drag.is_some(),
                    session.showed_frame(),
                )
            {
                subs.push(
                    iced::time::every(Duration::from_millis(33))
                        .map(|_| Message::VideoControls(VideoMessage::Tick)),
                );
            }
        }

        // A held edge press has no OS key-repeat, so drive it here. Leaving
        // the strip clears edge_held, so this stops the moment the cursor does.
        if viewer.edge_held.is_some() {
            subs.push(
                iced::time::every(crate::app::EDGE_NAV_REPEAT)
                    .map(|_| Message::Viewer(ViewerMessage::EdgeRepeat)),
            );
        }

        // Keep the file list in sync with the folder on disk.
        if let Some(watch) = &viewer.folder_watch {
            subs.push(Subscription::run_with(watch.clone(), watch_stream));
        }
    }

    subs
}

/// Whether a paused video session still has per-tick work, so the slow tick
/// timer stays armed. Paused controls rest fully visible (opacity 1), so a
/// lower opacity means the fade is still easing. A mid-flight seek drag needs
/// ticks for its release, and a session that has yet to show a frame still
/// needs polling: a paused seek or frame step delivers exactly one frame, and
/// a setup failure surfaces through tick. Any event that recreates this work
/// (pause, seek, a fresh session) re-arms the subscription on its update.
fn paused_video_needs_tick(controls_opacity: f32, seeking: bool, showed_frame: bool) -> bool {
    controls_opacity < 1.0 || seeking || !showed_frame
}

/// Watch config.toml for hand-edits and reparse it live, so settings changes
/// apply without a relaunch. App-level (one watcher, not per-window).
fn config_watch() -> Subscription<Envelope> {
    Subscription::run(config_watch_stream)
}

/// Read and parse config.toml on each change (off the update thread), emitting
/// the new config or an invalid-parse signal. A read failure (mid-write) is
/// skipped. The next event retries. The app's own atomic saves trip this too,
/// but the update side ignores a reload equal to the in-memory config.
fn config_watch_stream() -> impl Stream<Item = Envelope> {
    use notify::{RecursiveMode, Watcher};

    iced::stream::channel(
        4,
        |mut output: iced::futures::channel::mpsc::Sender<Envelope>| async move {
            let Some(path) = crate::config::AppConfig::path() else {
                return;
            };
            let Some(dir) = path.parent().map(std::path::Path::to_path_buf) else {
                return;
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            let watched = path.clone();
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res
                    && event.paths.contains(&watched)
                {
                    let _ = tx.send(());
                }
            });
            let Ok(mut watcher) = watcher else {
                return;
            };
            // Watch the directory (notify cannot watch a not-yet-existing file).
            // On a fresh install the directory does not exist yet either, and a
            // failed watch never restarts (the subscription identity is fixed),
            // so create it here the way the first save would.
            let _ = std::fs::create_dir_all(&dir);
            if watcher.watch(&dir, RecursiveMode::NonRecursive).is_err() {
                return;
            }
            while rx.recv().await.is_some() {
                // Let an editor's write/rename burst settle before reading once.
                while let Ok(again) =
                    tokio::time::timeout(Duration::from_millis(300), rx.recv()).await
                {
                    if again.is_none() {
                        return;
                    }
                }
                let envelope = match std::fs::read_to_string(&path) {
                    Ok(text) => match crate::config::AppConfig::try_from_toml(&text) {
                        Ok(config) => Envelope::ConfigReloaded(Box::new(config)),
                        Err(_) => Envelope::ConfigInvalid,
                    },
                    // Transient (read raced a write). Wait for the next event.
                    Err(_) => continue,
                };
                if output.send(envelope).await.is_err() {
                    return;
                }
            }
        },
    )
}

/// Buffered changes from the scan and later filesystem events share one stream.
/// Changed files are announced at once, and again with the rescan when the
/// folder has gone quiet.
fn watch_stream(watch: &Arc<FolderWatch>) -> impl Stream<Item = Message> + use<> {
    let watch = watch.clone();
    iced::stream::channel(
        4,
        move |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let Some(mut rx) = watch.take_receiver() else {
                return;
            };
            let dir = watch.dir.clone();
            while rx.recv().await.is_some() {
                let mut burst = Changes::default();
                // Drain the burst until the folder goes quiet, then refresh once.
                loop {
                    let changed = watch.take_changed();
                    if !changed.is_empty() {
                        burst.extend(&changed);
                        let message = Message::Media(MediaMessage::FilesChanged(changed));
                        if output.send(message).await.is_err() {
                            return;
                        }
                    }
                    match tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
                        Ok(Some(())) => {}
                        Ok(None) => return,
                        Err(_) => break,
                    }
                }
                if !burst.is_empty() {
                    let message = Message::Media(MediaMessage::FilesSettled(burst));
                    if output.send(message).await.is_err() {
                        return;
                    }
                }
                if output
                    .send(Message::Open(OpenMessage::DirectoryChanged(dir.clone())))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        },
    )
}

/// Returns true if the key is a forward navigation key (ArrowRight or D).
fn is_forward_key(key: &Key) -> bool {
    matches!(key, Key::Named(Named::ArrowRight))
        || matches!(key, Key::Character(c) if c.as_ref() == "d")
}

/// Returns true if the key is a backward navigation key (ArrowLeft or A).
fn is_backward_key(key: &Key) -> bool {
    matches!(key, Key::Named(Named::ArrowLeft))
        || matches!(key, Key::Character(c) if c.as_ref() == "a")
}

/// Whether a focused widget captured this keyboard event, so the global
/// shortcut table should leave it alone (the rename input owns its keys).
fn shortcut_suppressed(event: &Event, status: event::Status) -> bool {
    status == event::Status::Captured
        && matches!(
            event,
            Event::Keyboard(
                keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }
            )
        )
}

/// Floor between bare cursor-move messages: every message redraws every
/// window, so mouse-rate messages starve the rearmost window's repaints.
const BARE_MOVE_INTERVAL: Duration = Duration::from_millis(16);

static LEFT_HELD: AtomicBool = AtomicBool::new(false);
static LAST_BARE_MOVE_MS: AtomicU64 = AtomicU64::new(0);
static MOVE_CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Whether this cursor move becomes a message: full rate while panning,
/// floored otherwise.
fn move_passes(now_ms: u64, panning: bool, last_emit: &AtomicU64) -> bool {
    if panning {
        return true;
    }
    let last = last_emit.load(Ordering::Relaxed);
    // Saturate rather than wrap when a stale stamp outruns the clock.
    if now_ms.saturating_sub(last) < BARE_MOVE_INTERVAL.as_millis() as u64 && last != 0 {
        return false;
    }
    last_emit.store(now_ms.max(1), Ordering::Relaxed);
    true
}

fn handle_event(event: Event, status: event::Status, _id: window::Id) -> Option<Message> {
    if shortcut_suppressed(&event, status) {
        return None;
    }
    match &event {
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::Window(WindowMessage::ModifiersChanged(*modifiers)))
        }

        // --- Keyboard: initial press ---
        Event::Keyboard(keyboard::Event::KeyPressed {
            key, repeat: false, ..
        }) if is_forward_key(key) => Some(Message::Viewer(ViewerMessage::Next)),

        Event::Keyboard(keyboard::Event::KeyPressed {
            key, repeat: false, ..
        }) if is_backward_key(key) => Some(Message::Viewer(ViewerMessage::Prev)),

        // --- Keyboard: everything else goes through the shortcut table.
        // `modified_key` includes shift effects, so "?" and "R" arrive
        // as themselves rather than "/" and "r".
        Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key,
            modifiers,
            repeat: false,
            ..
        }) => shortcuts::map_press(modified_key, *modifiers),

        // --- Keyboard: OS key-repeat ---
        Event::Keyboard(keyboard::Event::KeyPressed {
            key, repeat: true, ..
        }) if is_forward_key(key) => Some(Message::Viewer(ViewerMessage::NextRepeat)),

        Event::Keyboard(keyboard::Event::KeyPressed {
            key, repeat: true, ..
        }) if is_backward_key(key) => Some(Message::Viewer(ViewerMessage::PrevRepeat)),

        // --- Keyboard: key released ---
        Event::Keyboard(keyboard::Event::KeyReleased { key, .. }) if is_forward_key(key) => {
            Some(Message::Viewer(ViewerMessage::NextReleased))
        }

        Event::Keyboard(keyboard::Event::KeyReleased { key, .. }) if is_backward_key(key) => {
            Some(Message::Viewer(ViewerMessage::PrevReleased))
        }

        // --- Mouse: back/forward buttons (single navigation, no hold) ---
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => {
            Some(Message::Viewer(ViewerMessage::Next))
        }
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => {
            Some(Message::Viewer(ViewerMessage::Prev))
        }

        // --- Mouse: cursor moved (for drag panning) ---
        Event::Mouse(mouse::Event::CursorMoved { position }) => {
            let now = MOVE_CLOCK.elapsed().as_millis() as u64;
            move_passes(now, LEFT_HELD.load(Ordering::Relaxed), &LAST_BARE_MOVE_MS)
                .then(|| Message::Viewer(ViewerMessage::DragMove(*position)))
        }
        Event::Mouse(mouse::Event::CursorLeft) => Some(Message::Viewer(ViewerMessage::CursorLeft)),

        // --- Mouse: left button pressed (start of a possible pan) ---
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
            LEFT_HELD.store(true, Ordering::Relaxed);
            None
        }

        // --- Mouse: left button released (end drag) ---
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            LEFT_HELD.store(false, Ordering::Relaxed);
            Some(Message::Viewer(ViewerMessage::DragEnd))
        }

        // --- File drop ---
        Event::Window(window::Event::FileDropped(path)) => {
            Some(Message::Open(OpenMessage::FileDropped(path.clone())))
        }

        // --- Window resized ---
        Event::Window(window::Event::Resized(size)) => {
            Some(Message::Window(WindowMessage::Resized(*size)))
        }
        Event::Window(window::Event::Moved(point)) => {
            Some(Message::Window(WindowMessage::Moved(*point)))
        }

        // --- Window focus changed ---
        Event::Window(window::Event::Focused) => {
            Some(Message::Window(WindowMessage::Focused(true)))
        }
        Event::Window(window::Event::Unfocused) => {
            Some(Message::Window(WindowMessage::Focused(false)))
        }

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The next message from a watched folder. The limit only ends a test that
    /// would wait forever.
    async fn next_message(stream: &mut (impl Stream<Item = Message> + Unpin)) -> Message {
        use iced::futures::StreamExt;
        tokio::time::timeout(Duration::from_secs(60), stream.next())
            .await
            .expect("the watcher should report this")
            .unwrap()
    }

    /// The next message that asks for a rescan, past the ones naming files.
    async fn next_rescan(stream: &mut (impl Stream<Item = Message> + Unpin)) -> Message {
        loop {
            let message = next_message(stream).await;
            if !matches!(message, Message::Media(_)) {
                return message;
            }
        }
    }

    /// Wait until the folder has settled after a change to `path`. Returns the
    /// files named as changed up to then.
    async fn settled(
        stream: &mut (impl Stream<Item = Message> + Unpin),
        path: &std::path::Path,
    ) -> std::collections::HashSet<std::path::PathBuf> {
        let mut named = std::collections::HashSet::new();
        loop {
            match next_message(stream).await {
                Message::Media(MediaMessage::FilesChanged(changes)) => named.extend(changes.files),
                Message::Media(MediaMessage::FilesSettled(changes))
                    if changes.files.contains(path) =>
                {
                    return named;
                }
                _ => {}
            }
        }
    }

    /// Write `name` and wait for its event. The system reports events in order,
    /// so none from before are left, however late it reports them.
    async fn catch_up(
        stream: &mut (impl Stream<Item = Message> + Unpin),
        dir: &std::path::Path,
        name: &str,
    ) -> std::collections::HashSet<std::path::PathBuf> {
        let marker = dir.join(name);
        std::fs::write(&marker, []).unwrap();
        let named = settled(stream, &marker).await;
        next_rescan(stream).await;
        named
    }

    #[tokio::test]
    async fn every_way_of_saving_names_the_file_at_once_and_when_settled() {
        let dir = tempfile::tempdir().unwrap();
        let [in_place, replaced] = ["a.png", "b.png"].map(|name| dir.path().join(name));
        std::fs::write(&in_place, [0]).unwrap();
        std::fs::write(&replaced, [0]).unwrap();
        let watch = FolderWatch::new(dir.path().to_path_buf()).unwrap();
        let stream = watch_stream(&watch);
        tokio::pin!(stream);
        catch_up(&mut stream, dir.path(), "marker.png").await;

        std::fs::write(&in_place, [1; 2]).unwrap();
        assert!(settled(&mut stream, &in_place).await.contains(&in_place));

        let temp = dir.path().join("b.tmp");
        std::fs::write(&temp, [2; 3]).unwrap();
        std::fs::rename(&temp, &replaced).unwrap();
        assert!(settled(&mut stream, &replaced).await.contains(&replaced));
    }

    #[tokio::test]
    async fn unchanged_folder_does_not_trigger_an_attachment_rescan() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, []).unwrap();
        let watch = FolderWatch::new(dir.path().to_path_buf()).unwrap();
        let stream = watch_stream(&watch);
        tokio::pin!(stream);
        catch_up(&mut stream, dir.path(), "before.png").await;
        let files = crate::nav::scan_directory(dir.path()).unwrap();
        assert!(files.contains(&path));
        std::fs::read(&path).unwrap();
        let named = catch_up(&mut stream, dir.path(), "after.png").await;
        assert!(!named.contains(&path), "{named:?}");
    }

    #[tokio::test]
    async fn folder_watch_buffers_opening_changes_and_reports_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let watch = FolderWatch::new(dir.path().to_path_buf()).unwrap();
        let during_open = dir.path().join("during_open.png");
        std::fs::write(&during_open, []).unwrap();
        let stream = watch_stream(&watch);
        tokio::pin!(stream);
        let is_rescan = |message: Message| {
            assert!(
                matches!(message, Message::Open(OpenMessage::DirectoryChanged(path)) if path == dir.path())
            );
        };
        settled(&mut stream, &during_open).await;
        is_rescan(next_rescan(&mut stream).await);

        let added = dir.path().join("added.png");
        std::fs::write(&added, []).unwrap();
        settled(&mut stream, &added).await;
        is_rescan(next_rescan(&mut stream).await);

        std::fs::remove_file(&added).unwrap();
        is_rescan(next_rescan(&mut stream).await);
    }

    #[tokio::test]
    async fn external_edits_and_replacements_refresh_cached_sort_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("a.png");
        let renamed = dir.path().join("b.png");
        std::fs::write(&original, [0]).unwrap();
        let watch = FolderWatch::new(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            watch.metadata.read(vec![original.clone()], false)[0].size,
            1
        );
        let stream = watch_stream(&watch);
        tokio::pin!(stream);
        for step in 0..4 {
            let expected = match step {
                0 => {
                    std::fs::write(&original, [0; 2]).unwrap();
                    vec![(original.clone(), 2)]
                }
                1 => {
                    std::fs::rename(&original, &renamed).unwrap();
                    vec![(renamed.clone(), 2)]
                }
                2 => {
                    std::fs::remove_file(&renamed).unwrap();
                    vec![]
                }
                _ => {
                    std::fs::write(&original, [0; 3]).unwrap();
                    vec![(original.clone(), 3)]
                }
            };
            // A rescan for an earlier change can still arrive first.
            loop {
                next_rescan(&mut stream).await;
                let files = crate::nav::scan_directory_unsorted(dir.path()).unwrap();
                let values = watch.metadata.read(files, false);
                let found: Vec<_> = values.into_iter().map(|v| (v.path, v.size)).collect();
                if found == expected {
                    break;
                }
            }
        }
    }

    fn id() -> window::Id {
        window::Id::unique()
    }

    fn handle(event: Event) -> Option<Message> {
        handle_event(event, event::Status::Ignored, id())
    }

    #[test]
    fn forward_keys_are_arrow_right_and_d() {
        assert!(is_forward_key(&Key::Named(Named::ArrowRight)));
        assert!(is_forward_key(&Key::Character("d".into())));
        assert!(!is_forward_key(&Key::Named(Named::ArrowLeft)));
        assert!(!is_forward_key(&Key::Character("x".into())));
    }

    #[test]
    fn backward_keys_are_arrow_left_and_a() {
        assert!(is_backward_key(&Key::Named(Named::ArrowLeft)));
        assert!(is_backward_key(&Key::Character("a".into())));
        assert!(!is_backward_key(&Key::Named(Named::ArrowRight)));
    }

    #[test]
    fn mouse_forward_and_back_buttons_navigate() {
        let fwd = handle(Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Forward,
        )));
        assert!(matches!(fwd, Some(Message::Viewer(ViewerMessage::Next))));
        let back = handle(Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Back,
        )));
        assert!(matches!(back, Some(Message::Viewer(ViewerMessage::Prev))));
    }

    #[test]
    fn cursor_motion_drives_drag_panning() {
        let moved = handle(Event::Mouse(mouse::Event::CursorMoved {
            position: iced::Point::new(3.0, 4.0),
        }));
        assert!(matches!(
            moved,
            Some(Message::Viewer(ViewerMessage::DragMove(_)))
        ));
        let left = handle(Event::Mouse(mouse::Event::CursorLeft));
        assert!(matches!(
            left,
            Some(Message::Viewer(ViewerMessage::CursorLeft))
        ));
        let up = handle(Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        )));
        assert!(matches!(up, Some(Message::Viewer(ViewerMessage::DragEnd))));
    }

    /// Click at this point of the window, sending on all that comes of it.
    fn click_at(app: &mut crate::app::App, id: window::Id, at: iced::Point) {
        for event in iced_test::simulator::click() {
            let size = app.windows[&id].window_size;
            let view = crate::app::view(app, id);
            let mut ui = iced_test::Simulator::with_size(Default::default(), size, view);
            ui.point_at(at);
            let _ = ui.simulate([event.clone()]);
            let of_widgets: Vec<_> = ui.into_messages().collect();
            let after = handle(event).map(|message| Envelope::Win(id, message));
            for message in of_widgets.into_iter().chain(after) {
                let _ = crate::app::update(app, message);
            }
        }
    }

    #[test]
    fn only_the_toolbar_switch_keeps_the_context_menu_open() {
        use crate::app::test_support::{into_app, open_menu_on, viewing_app};
        let mut app = viewing_app(&["/pics/a.png"], 0);
        app.window.last_cursor_pos = iced::Point::new(200.0, 100.0);
        open_menu_on(&mut app, "/pics/a.png");
        let (mut app, id) = into_app(app);
        let first_item = |app: &crate::app::App| {
            let size = app.windows[&id].window_size;
            let view = crate::app::view(app, id);
            let mut ui = iced_test::Simulator::with_size(Default::default(), size, view);
            ui.find("Copy image").unwrap().bounds()
        };

        for _ in 0..2 {
            let shown = app.shared.config.standard.chrome.toolbar;
            let item = first_item(&app);
            // The switch is in the row above, with a line in between.
            click_at(&mut app, id, item.center() - iced::Vector::new(0.0, 29.0));
            assert_ne!(app.shared.config.standard.chrome.toolbar, shown);
            assert!(app.windows[&id].context_menu_pos.is_some());
        }

        let item = first_item(&app);
        let line = iced::Point::new(item.center_x(), item.center_y() - 14.5);
        click_at(&mut app, id, line);
        assert!(app.windows[&id].context_menu_pos.is_none());
    }

    #[test]
    fn bare_moves_are_floored_and_pans_pass_at_full_rate() {
        let gate = AtomicU64::new(0);
        // First bare move passes and stamps the gate.
        assert!(move_passes(100, false, &gate));
        // A same-frame follow-up is swallowed; the next frame passes.
        assert!(!move_passes(101, false, &gate));
        assert!(move_passes(
            100 + BARE_MOVE_INTERVAL.as_millis() as u64,
            false,
            &gate
        ));
        // Mid-pan moves always pass and leave the gate stamp alone.
        assert!(move_passes(102, true, &gate));
        assert!(move_passes(103, true, &gate));
        // A clock reading behind the stamp stays swallowed instead of wrapping.
        assert!(!move_passes(50, false, &gate));
    }

    #[test]
    fn window_resize_maps_to_a_resize_message() {
        let msg = handle(Event::Window(window::Event::Resized(iced::Size::new(
            640.0, 480.0,
        ))));
        assert!(matches!(
            msg,
            Some(Message::Window(WindowMessage::Resized(_)))
        ));
    }

    #[test]
    fn file_drop_maps_to_an_open_message() {
        let msg = handle(Event::Window(window::Event::FileDropped(
            std::path::PathBuf::from("x.png"),
        )));
        assert!(matches!(
            msg,
            Some(Message::Open(OpenMessage::FileDropped(_)))
        ));
    }

    #[test]
    fn unhandled_events_produce_no_message() {
        let msg = handle(Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Middle,
        )));
        assert!(msg.is_none());
    }

    #[test]
    fn paused_video_ticks_only_while_work_remains() {
        // A settled paused video (controls fully up, no drag, frame shown)
        // needs no timer: this is what stops the perpetual 30Hz redraw.
        assert!(!paused_video_needs_tick(1.0, false, true));
        // The control fade is still easing up.
        assert!(paused_video_needs_tick(0.4, false, true));
        // A seek drag is mid-flight.
        assert!(paused_video_needs_tick(1.0, true, true));
        // The session has not shown its frame yet (a paused seek/step lands
        // one frame, and a setup failure surfaces through tick).
        assert!(paused_video_needs_tick(1.0, false, false));
    }

    #[test]
    fn captured_keyboard_events_are_suppressed() {
        let key = Event::Keyboard(keyboard::Event::KeyReleased {
            key: Key::Named(Named::Control),
            modified_key: Key::Named(Named::Control),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::ControlLeft),
            location: keyboard::Location::Left,
            modifiers: keyboard::Modifiers::default(),
        });
        assert!(shortcut_suppressed(&key, event::Status::Captured));
        assert!(!shortcut_suppressed(&key, event::Status::Ignored));
        // A text field in use must not hide which modifiers are down.
        let modifiers = keyboard::Event::ModifiersChanged(keyboard::Modifiers::CTRL);
        let modifiers = Event::Keyboard(modifiers);
        assert!(!shortcut_suppressed(&modifiers, event::Status::Captured));
        // Mouse events pass through even when captured.
        let mouse = Event::Mouse(mouse::Event::CursorLeft);
        assert!(!shortcut_suppressed(&mouse, event::Status::Captured));
    }
}
