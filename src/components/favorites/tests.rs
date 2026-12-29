use std::path::Path;
use std::sync::Arc;

use iced::futures::StreamExt;
use iced::futures::executor::block_on_stream;
use iced::{Task, window};
use iced_test::simulator;

use super::*;
use crate::app::WindowMessage;
use crate::app::test_support::{TestApp, into_app, viewing_app};
use crate::app::update::update as update_app;
use crate::components::toolbar::OpenMenu;
use crate::media::pipeline::Source;

/// The list saved in `dir`.
fn load(dir: &Path) -> Favorites {
    Favorites::load(Some(dir.join("favorites.toml")))
}

/// Turns on favorites with `files` saved in `dir`.
fn enable(app: &mut TestApp, dir: &Path, files: &[PathBuf]) {
    let mut favorites = load(dir);
    for file in files {
        if !favorites.contains(file) {
            favorites.toggle(file.clone());
        }
    }
    runtime().block_on(favorites.save()).unwrap();
    app.shared.config.advanced.favorites.enabled = true;
    app.shared.favorites = favorites;
}

fn saved(dir: &Path) -> Vec<PathBuf> {
    load(dir).files().values().cloned().collect()
}

/// A window at `current`, with `favorites` saved in `dir`.
fn window_at(dir: &Path, current: &Path, favorites: &[PathBuf]) -> (App, window::Id) {
    let mut app = viewing_app(&[current.to_str().unwrap()], 0);
    enable(&mut app, dir, favorites);
    into_app(app)
}

fn image(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, name).unwrap();
    path
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
}

/// Runs `task` and everything it leads to for the list, folders and sorting.
fn settle(app: &mut App, task: Task<Envelope>) {
    let runtime = runtime();
    let _context = runtime.enter();
    let mut tasks = vec![task];
    while let Some(task) = tasks.pop() {
        let Some(stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        let actions = stream.filter_map(async |action| match action {
            iced_runtime::Action::Output(envelope) => Some(envelope),
            _ => None,
        });
        for envelope in block_on_stream(Box::pin(actions)) {
            if matters(&envelope) {
                tasks.push(apply(app, envelope));
            }
        }
    }
}

/// Updates the app and returns what is left to do, unless a toast came up. Then
/// that is mostly waiting for it to go away.
fn apply(app: &mut App, envelope: Envelope) -> Task<Envelope> {
    let shown = |app: &App| {
        app.windows
            .values()
            .map(|win| win.next_toast_id)
            .sum::<u64>()
    };
    let before = shown(app);
    let task = update_app(app, envelope);
    if shown(app) == before {
        task
    } else {
        Task::none()
    }
}

fn matters(envelope: &Envelope) -> bool {
    use crate::app::MediaMessage;
    matches!(
        envelope,
        Envelope::Win(
            _,
            AppMessage::Favorites(_)
                | AppMessage::Open(_)
                | AppMessage::Modal(ModalMessage::RenameFinished(..))
                | AppMessage::Media(MediaMessage::SortCompleted { .. } | MediaMessage::Resorted(_))
        )
    )
}

fn send(app: &mut App, id: window::Id, message: impl Into<AppMessage>) {
    let runtime = runtime();
    let task = {
        let _context = runtime.enter();
        apply(app, Envelope::Win(id, message.into()))
    };
    settle(app, task);
}

/// Sends `message` and drops the work it starts.
fn press(app: &mut TestApp, message: Message) {
    let runtime = runtime();
    let _context = runtime.enter();
    let _ = update(&mut app.window, &mut app.shared, message);
}

fn toasts(app: &App, id: window::Id) -> Vec<&str> {
    let toasts = app.windows[&id].toasts.iter();
    toasts.map(|toast| toast.text.as_str()).collect()
}

/// Adds another window at `current`.
fn second_window(app: &mut App, current: &Path) -> window::Id {
    let other = viewing_app(&[current.to_str().unwrap()], 0).window;
    let id = other.id;
    app.windows.insert(id, other);
    id
}

#[test]
fn starring_saves_the_image_and_starring_it_again_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, &[]);

    send(&mut app, id, Message::Toggle);
    assert!(app.shared.favorites.contains(&a));
    assert_eq!(saved(dir.path()), std::slice::from_ref(&a));
    assert!(toasts(&app, id).is_empty(), "the footer's star shows it");

    send(&mut app, id, Message::Toggle);
    assert!(!app.shared.favorites.contains(&a));
    assert!(saved(dir.path()).is_empty());
}

#[test]
fn a_relative_path_is_the_same_favorite() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = viewing_app(&["a.png"], 0);
    let absolute = std::path::absolute("a.png").unwrap();
    enable(&mut app, dir.path(), &[absolute]);
    assert!(app.shared.favorites.contains(Path::new("a.png")));
    press(&mut app, Message::Toggle);
    assert!(app.shared.favorites.files().is_empty());
}

#[test]
fn a_toast_confirms_a_star_only_while_the_footer_is_hidden() {
    let dir = tempfile::tempdir().unwrap();
    for (footer, fullscreen, expected) in [
        (true, false, None),
        (false, false, Some("Added to favorites")),
        (true, true, Some("Added to favorites")),
    ] {
        let mut app = viewing_app(&["a.png"], 0);
        enable(&mut app, dir.path(), &[]);
        app.shared.config.standard.chrome.footer = footer;
        app.window.fullscreen = fullscreen;
        press(&mut app, Message::Toggle);
        let toast = app.window.toasts.first().map(|toast| toast.text.as_str());
        assert_eq!(toast, expected);
    }
}

#[test]
fn images_in_archives_cannot_be_starred() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = archive_app(dir.path());
    enable(&mut app, dir.path(), &[]);
    press(&mut app, Message::Toggle);
    assert!(app.shared.favorites.files().is_empty());
    assert!(app.window.toasts[0].text.contains("archives"));
    let star = footer_star(&app.window, &app.shared).unwrap();
    let mut ui = simulator(star);
    let _ = ui.click(star_glyph(false));
    assert_eq!(ui.into_messages().count(), 0);
}

fn archive_app(dir: &Path) -> TestApp {
    use std::io::Write;
    let path = dir.join("images.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for name in ["1.png", "2.png"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"image").unwrap();
    }
    zip.finish().unwrap();
    let index = crate::media::archive::ArchiveIndex::open(&path).unwrap();
    let mut app = viewing_app(&["1.png", "2.png"], 1);
    app.viewer_mut().unwrap().source = Source::Archive(Arc::new(index));
    app
}

/// The icon font's character for the star.
fn star_glyph(filled: bool) -> &'static str {
    if filled { "\u{F586}" } else { "\u{F588}" }
}

#[test]
fn the_footer_star_shows_and_toggles_the_current_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = viewing_app(&["a.png"], 0);
    enable(&mut app, dir.path(), &[]);
    for starred in [false, true] {
        let star = footer_star(&app.window, &app.shared).unwrap();
        let mut ui = simulator(star);
        assert!(ui.find(star_glyph(!starred)).is_err());
        let _ = ui.click(star_glyph(starred));
        let messages: Vec<_> = ui.into_messages().collect();
        let [AppMessage::Favorites(message)] = &messages[..] else {
            panic!("{messages:?}");
        };
        press(&mut app, message.clone());
    }
}

#[test]
fn a_delete_that_outlives_its_window_still_updates_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let (mut app, _) = window_at(dir.path(), &b, &[a.clone(), b.clone()]);
    let closed = window::Id::unique();
    send(
        &mut app,
        closed,
        ModalMessage::DeleteFinished(a, Ok(()), None),
    );
    assert_eq!(saved(dir.path()), [b]);
}

#[test]
fn nothing_shows_and_no_key_works_while_favorites_are_off() {
    let mut app = viewing_app(&["a.png"], 0);
    app.window.open_menu = Some(OpenMenu::File);
    let (mut app, id) = into_app(app);
    for shown in [true, false] {
        app.shared.config.advanced.favorites.enabled = shown;
        let mut ui = simulator(crate::app::view(&app, id));
        assert_eq!(ui.find(star_glyph(false)).is_ok(), shown);
    }
    send(&mut app, id, Message::Toggle);
    assert!(app.windows[&id].open_menu.is_some());
    assert!(app.windows[&id].toasts.is_empty());
    assert!(app.shared.favorites.files().is_empty());
}

#[test]
fn a_failed_save_says_so_and_the_next_one_saves_everything() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, &[]);
    let other = second_window(&mut app, &b);
    // A folder in its place can't be replaced by a file.
    let file = dir.path().join("favorites.toml");
    std::fs::create_dir(&file).unwrap();
    send(&mut app, id, Message::Toggle);
    assert!(toasts(&app, id)[0].starts_with("Couldn't save favorites"));

    std::fs::remove_dir(&file).unwrap();
    send(&mut app, other, Message::Toggle);
    assert_eq!(saved(dir.path()), [a, b]);
}

#[test]
fn a_file_that_cannot_be_read_is_reported_and_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, &[]);
    let file = dir.path().join("favorites.toml");
    std::fs::write(&file, "files = [").unwrap();
    app.shared.favorites = load(dir.path());
    send(&mut app, id, Message::Toggle);
    assert!(toasts(&app, id)[0].starts_with("Couldn't read favorites"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "files = [");
}

#[test]
fn closing_the_window_saves_the_last_change() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, &[]);
    drop(update_app(
        &mut app,
        Envelope::Win(id, Message::Toggle.into()),
    ));
    assert!(saved(dir.path()).is_empty());
    send(&mut app, id, WindowMessage::CloseRequested(id));
    assert_eq!(saved(dir.path()), [a]);
}

#[test]
fn turning_favorites_on_reads_the_saved_list() {
    let (mut app, id) = into_app(viewing_app(&["a.png"], 0));
    let mut config = app.shared.config.clone();
    config.advanced.favorites.enabled = true;
    let task = update_app(&mut app, Envelope::ConfigReloaded(Box::new(config)));
    settle(&mut app, task);
    // A test has no place to save its list, which shows only once it was read.
    send(&mut app, id, Message::Toggle);
    assert!(toasts(&app, id)[0].starts_with("Couldn't"));
}

#[test]
fn a_name_that_text_cannot_hold_is_refused() {
    #[cfg(windows)]
    let name = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0x61, 0xD800])
    };
    #[cfg(unix)]
    let name = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![0x61, 0xFF])
    };
    let dir = tempfile::tempdir().unwrap();
    let mut app = viewing_app(&["a.png"], 0);
    enable(&mut app, dir.path(), &[]);
    let odd = vec![PathBuf::from(name)];
    app.viewer_mut().unwrap().nav.replace_files(odd);
    press(&mut app, Message::Toggle);
    assert!(app.window.toasts[0].text.starts_with("Couldn't save"));
    assert!(app.shared.favorites.files().is_empty());
}
