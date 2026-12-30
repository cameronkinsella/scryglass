use std::path::Path;

use iced::futures::StreamExt;
use iced::futures::executor::block_on_stream;
use iced::{Task, window};
use iced_test::simulator;

use super::*;
use crate::app::state::Session;
use crate::app::test_support::{TestApp, empty_app, into_app, viewing_app};
use crate::app::update::update as update_app;
use crate::app::{Modal, OpenMessage, ToolbarMessage, ViewerMessage, WindowMessage};
use crate::components::toolbar::OpenMenu;
use crate::config::SortKey;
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

fn viewer(app: &App, id: window::Id) -> &crate::app::state::Viewer {
    app.windows[&id].viewer().unwrap()
}

fn names(app: &App, id: window::Id) -> Vec<String> {
    let files = viewer(app, id).nav.files().iter();
    files
        .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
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

/// The icon font's character for the toolbar button.
const BOOKMARK_GLYPH: &str = "\u{F199}";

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
fn the_toolbar_button_opens_the_list_and_keeps_the_toolbar_as_high() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = viewing_app(&["a.png"], 0);
    enable(&mut app, dir.path(), &[]);
    let content_top = |app: &TestApp| {
        let page = iced::widget::column![
            crate::components::toolbar::view(&app.window, &app.shared),
            iced::widget::text("below"),
        ];
        let mut ui = simulator(page);
        let has_button = ui.find(BOOKMARK_GLYPH).is_ok();
        (has_button, ui.find("below").unwrap().bounds().y)
    };
    let (without, top) = content_top(&app);
    app.shared.config.standard.chrome.favorites_button = true;
    let (with, top_with) = content_top(&app);
    assert!(!without && with);
    assert_eq!(top, top_with);

    let mut ui = simulator(crate::components::toolbar::view(&app.window, &app.shared));
    let _ = ui.click(BOOKMARK_GLYPH);
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(matches!(
        messages[..],
        [AppMessage::Favorites(Message::ToggleList)]
    ));
}

#[test]
fn the_list_opens_at_the_current_favorite_and_closes_where_it_was_opened() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    let b = image(dir.path(), "two/b.png");
    let c = image(dir.path(), "two/c.png");
    let other = image(dir.path(), "two/other.png");
    let (mut app, id) = window_at(dir.path(), &b, &[c, b.clone(), a]);

    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["a.png", "b.png", "c.png"]);
    assert_eq!(viewer(&app, id).nav.current(), b);
    assert!(app.windows[&id].opening_since.is_none());

    send(&mut app, id, ViewerMessage::First);
    send(&mut app, id, Message::ToggleList);
    assert!(viewer(&app, id).favorites.is_none());
    assert_eq!(names(&app, id), ["b.png", "c.png", "other.png"]);
    assert_eq!(viewer(&app, id).nav.current(), b);

    // An image that isn't a favorite has no place in the list.
    send(&mut app, id, OpenMessage::FileDropped(other.clone()));
    send(&mut app, id, Message::ToggleList);
    assert_eq!(viewer(&app, id).nav.cursor(), 0);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(viewer(&app, id).nav.current(), other);
}

#[test]
fn closing_the_list_goes_back_to_an_archive_or_an_empty_window() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let mut app = archive_app(dir.path());
    enable(&mut app, dir.path(), std::slice::from_ref(&a));
    let (mut app, id) = into_app(app);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(viewer(&app, id).nav.current(), a);
    send(&mut app, id, Message::ToggleList);
    assert!(!viewer(&app, id).is_fs());
    assert_eq!(viewer(&app, id).nav.current(), Path::new("2.png"));

    let mut app = empty_app();
    enable(&mut app, dir.path(), std::slice::from_ref(&a));
    let (mut app, id) = into_app(app);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(viewer(&app, id).nav.current(), a);
    send(&mut app, id, Message::ToggleList);
    assert!(matches!(app.windows[&id].session, Session::Empty));
}

#[test]
fn going_back_to_a_deleted_image_opens_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    let b = image(dir.path(), "two/b.png");
    image(dir.path(), "two/c.png");
    let (mut app, id) = window_at(dir.path(), &b, std::slice::from_ref(&a));
    send(&mut app, id, Message::ToggleList);
    std::fs::remove_file(&b).unwrap();
    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["c.png"]);
}

#[test]
fn an_empty_list_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, &[]);
    send(&mut app, id, Message::ToggleList);
    assert!(viewer(&app, id).favorites.is_none());
    assert!(toasts(&app, id)[0].starts_with("No favorites yet"));
}

#[test]
fn pressing_again_while_the_list_is_opening_cancels_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let task = update_app(&mut app, Envelope::Win(id, Message::ToggleList.into()));
    assert!(app.windows[&id].opening_since.is_some());
    send(&mut app, id, Message::ToggleList);
    settle(&mut app, task);
    assert!(viewer(&app, id).favorites.is_none());
    assert!(app.windows[&id].opening_since.is_none());
}

#[test]
fn files_found_late_do_not_move_a_list_opened_at_the_current_favorite() {
    let dir = tempfile::tempdir().unwrap();
    let b = image(dir.path(), "b.png");
    let [a, c] = ["a.png", "c.png"].map(|name| dir.path().join(name));
    let (mut app, id) = window_at(dir.path(), &b, &[a.clone(), b.clone(), c.clone()]);
    send(&mut app, id, Message::ToggleList);
    let opened = app.windows[&id].favorites_opening.unwrap();
    let files = vec![a, b.clone()];
    send(&mut app, id, Message::Arrived { opened, files });
    assert_eq!(names(&app, id), ["a.png", "b.png"]);
    assert_eq!(viewer(&app, id).nav.current(), b);

    // From a list that was closed since.
    let opened = opened + std::time::Duration::from_secs(1);
    let files = vec![c];
    send(&mut app, id, Message::Arrived { opened, files });
    assert_eq!(names(&app, id), ["a.png", "b.png"]);
}

#[test]
fn an_unstarred_image_stays_until_the_list_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone()]);
    send(&mut app, id, Message::ToggleList);
    send(&mut app, id, Message::Toggle);
    assert_eq!(saved(dir.path()), [b]);
    assert_eq!(names(&app, id), ["a.png", "b.png"]);
    send(&mut app, id, Message::ToggleList);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["b.png"]);
}

#[test]
fn the_list_follows_the_sort_menu() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    let b = image(dir.path(), "two/b.png");
    let long = image(dir.path(), "two/0 long name.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b, long]);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["0 long name.png", "a.png", "b.png"]);

    // The images hold their names, so the long one is the largest.
    send(&mut app, id, ToolbarMessage::SetSortKey(SortKey::Size));
    assert_eq!(names(&app, id).last().unwrap(), "0 long name.png");
    assert_eq!(viewer(&app, id).nav.current(), a);
}

#[test]
fn a_change_in_the_folder_left_behind_does_not_replace_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    send(&mut app, id, Message::ToggleList);
    let changed = OpenMessage::DirectoryChanged(dir.path().to_path_buf());
    send(&mut app, id, changed);
    assert_eq!(names(&app, id), ["a.png"]);
}

#[test]
fn enter_opens_the_folder_of_a_favorite_unless_a_dialog_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    image(dir.path(), "one/0.png");
    let b = image(dir.path(), "two/b.png");
    image(dir.path(), "two/c.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone()]);

    // In a folder it does nothing, not even read it again.
    send(&mut app, id, ModalMessage::Submit);
    assert_eq!(names(&app, id), ["a.png"]);

    send(&mut app, id, Message::ToggleList);
    send(&mut app, id, ViewerMessage::Last);
    app.windows.get_mut(&id).unwrap().modal = Some(Modal::Settings);
    send(&mut app, id, ModalMessage::Submit);
    assert!(viewer(&app, id).favorites.is_some());

    let win = app.windows.get_mut(&id).unwrap();
    let cursor = win
        .viewer()
        .unwrap()
        .nav
        .files()
        .iter()
        .position(|f| *f == b);
    win.viewer_mut().unwrap().nav.set_cursor(cursor.unwrap());
    send(&mut app, id, ModalMessage::Submit);
    assert!(viewer(&app, id).favorites.is_none());
    assert_eq!(names(&app, id), ["b.png", "c.png"]);
    assert_eq!(viewer(&app, id).nav.current(), b);
}

#[test]
fn a_dialog_keeps_the_keys_but_not_the_results() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let opening = update_app(&mut app, Envelope::Win(id, Message::ToggleList.into()));
    app.windows.get_mut(&id).unwrap().modal = Some(Modal::Settings);
    send(&mut app, id, Message::Toggle);
    send(&mut app, id, Message::ToggleList);
    assert!(app.shared.favorites.contains(&a));
    settle(&mut app, opening);
    assert!(viewer(&app, id).favorites.is_some());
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
    app.shared.config.standard.chrome.favorites_button = true;
    app.window.open_menu = Some(OpenMenu::File);
    let (mut app, id) = into_app(app);
    for shown in [true, false] {
        app.shared.config.advanced.favorites.enabled = shown;
        let mut ui = simulator(crate::app::view(&app, id));
        for glyph in [star_glyph(false), BOOKMARK_GLYPH] {
            assert_eq!(ui.find(glyph).is_ok(), shown);
        }
    }
    send(&mut app, id, Message::Toggle);
    send(&mut app, id, Message::ToggleList);
    assert!(app.windows[&id].open_menu.is_some());
    assert!(app.windows[&id].toasts.is_empty());
    assert!(app.shared.favorites.files().is_empty());
}

#[test]
fn missing_files_are_skipped_but_stay_saved() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let missing = dir.path().join("gone/b.png");
    let favorites = [a.clone(), missing.clone()];
    let (mut app, id) = window_at(dir.path(), &a, &favorites);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["a.png"]);
    assert_eq!(saved(dir.path()), favorites);

    let dir = tempfile::tempdir().unwrap();
    let (mut app, id) = window_at(dir.path(), &a, &[missing]);
    send(&mut app, id, Message::ToggleList);
    assert!(viewer(&app, id).favorites.is_none());
    assert_eq!(toasts(&app, id), ["None of your favorites could be found"]);
}

#[test]
fn windows_browsing_the_list_follow_what_the_others_do() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let c = image(dir.path(), "c.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone()]);
    let other = second_window(&mut app, &c);
    send(&mut app, id, Message::ToggleList);
    send(&mut app, other, Message::Toggle);
    assert_eq!(names(&app, id), ["a.png", "b.png", "c.png"]);
    send(&mut app, other, Message::ToggleList);
    let win = app.windows.get_mut(&other).unwrap();
    win.viewer_mut().unwrap().nav.set_cursor(0);

    let z = dir.path().join("z.png");
    std::fs::rename(&a, &z).unwrap();
    let renamed = ModalMessage::RenameFinished(a, z.clone(), Ok(()), None);
    send(&mut app, id, renamed);
    assert_eq!(saved(dir.path()), [b.clone(), c.clone(), z.clone()]);
    for id in [id, other] {
        assert_eq!(names(&app, id), ["b.png", "c.png", "z.png"]);
        assert_eq!(viewer(&app, id).nav.current(), z);
    }

    std::fs::remove_file(&z).unwrap();
    send(&mut app, id, ModalMessage::DeleteFinished(z, Ok(()), None));
    for id in [id, other] {
        assert_eq!(names(&app, id), ["b.png", "c.png"]);
        assert_eq!(viewer(&app, id).nav.current(), c);
    }

    let failed = ModalMessage::DeleteFinished(b.clone(), Err("in use".into()), None);
    send(&mut app, id, failed);
    let left = app.shared.favorites.save();
    runtime().block_on(left).unwrap();
    assert_eq!(saved(dir.path()), [b, c]);
}

#[test]
fn going_back_follows_a_rename_made_in_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    send(&mut app, id, Message::ToggleList);
    let z = dir.path().join("z.png");
    std::fs::rename(&a, &z).unwrap();
    let renamed = ModalMessage::RenameFinished(a, z.clone(), Ok(()), None);
    send(&mut app, id, renamed);
    send(&mut app, id, Message::ToggleList);
    assert_eq!(viewer(&app, id).nav.current(), z);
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
fn turning_favorites_off_closes_the_list_and_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    send(&mut app, id, Message::ToggleList);
    let mut config = app.shared.config.clone();
    config.advanced.favorites.enabled = false;
    let task = update_app(&mut app, Envelope::ConfigReloaded(Box::new(config)));
    settle(&mut app, task);
    assert_eq!(names(&app, id), ["a.png", "b.png"]);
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

/// A window that isn't at a favorite and has opened the list at `c.png`. The
/// others, `a.png` and `b.png`, weren't there to be found.
fn list_at_c(dir: &Path) -> (App, window::Id, [PathBuf; 2]) {
    let c = image(dir, "c.png");
    let late = ["a.png", "b.png"].map(|name| dir.join(name));
    let other = image(dir, "other.png");
    let (mut app, id) = window_at(dir, &other, &[&late[..], &[c]].concat());
    send(&mut app, id, Message::ToggleList);
    assert_eq!(names(&app, id), ["c.png"]);
    (app, id, late)
}

fn arrived(app: &App, id: window::Id, file: &Path) -> Message {
    Message::Arrived {
        opened: app.windows[&id].favorites_opening.unwrap(),
        files: vec![file.to_path_buf()],
    }
}

#[test]
fn an_untouched_list_shows_its_first_image_as_files_are_found() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, b]) = list_at_c(dir.path());
    for message in [
        AppMessage::Viewer(ViewerMessage::EdgeEnter(
            crate::app::state::Direction::Forward,
        )),
        AppMessage::Viewer(ViewerMessage::DragMove(iced::Point::ORIGIN)),
        AppMessage::Window(WindowMessage::Focused(true)),
    ] {
        let _ = apply_in_runtime(&mut app, id, message);
    }
    for file in [b, a] {
        let message = arrived(&app, id, &file);
        send(&mut app, id, message);
        assert_eq!(viewer(&app, id).nav.current(), file);
    }

    // Both while the first is still being sorted.
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, b]) = list_at_c(dir.path());
    let sorts = [b, a.clone()].map(|file| {
        let message = arrived(&app, id, &file);
        apply_in_runtime(&mut app, id, message)
    });
    settle(&mut app, Task::batch(sorts));
    assert_eq!(names(&app, id), ["a.png", "b.png", "c.png"]);
    assert_eq!(viewer(&app, id).nav.current(), a);
}

#[test]
fn a_list_in_use_keeps_its_image_as_files_are_found() {
    use crate::app::ContextMenuMessage;
    for message in [
        AppMessage::Viewer(ViewerMessage::ZoomStep(1)),
        AppMessage::Viewer(ViewerMessage::Next),
        AppMessage::Viewer(ViewerMessage::Rotate(1)),
        AppMessage::Modal(ModalMessage::RequestRename),
        AppMessage::ContextMenu(ContextMenuMessage::Show),
        AppMessage::Favorites(Message::Toggle),
    ] {
        for already_found in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, id, [a, _]) = list_at_c(dir.path());
            let found = arrived(&app, id, &a);
            let sort = if already_found {
                let sort = apply_in_runtime(&mut app, id, found);
                let _ = apply_in_runtime(&mut app, id, message.clone());
                sort
            } else {
                let _ = apply_in_runtime(&mut app, id, message.clone());
                apply_in_runtime(&mut app, id, found)
            };
            settle(&mut app, sort);
            assert_eq!(names(&app, id), ["a.png", "c.png"]);
            assert_eq!(viewer(&app, id).nav.cursor(), 1, "{message:?}");
        }
    }
}

#[cfg(feature = "gallery")]
#[test]
fn what_is_done_with_a_photo_in_the_gallery_keeps_the_list_there() {
    use crate::app::GalleryMessage as Gallery;
    let index = 0;
    for (action, stays) in [
        ("open", true),
        ("open in a new window", true),
        ("menu", true),
        ("open and close the gallery", false),
        ("open one of an older list", false),
    ] {
        for already_found in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, id, [a, b]) = list_at_c(dir.path());
            let _ = apply_in_runtime(&mut app, id, Gallery::Toggle);
            let list = viewer(&app, id).gallery.as_ref().unwrap().list();
            let act = |app: &mut App| {
                let message = match action {
                    "open in a new window" => Gallery::OpenInNewWindow { list, index },
                    "menu" => Gallery::Menu { list, index },
                    "open and close the gallery" => Gallery::Toggle,
                    _ => Gallery::Open { list, index },
                };
                let _ = apply_in_runtime(app, id, message);
            };
            if action == "open one of an older list" {
                let found = arrived(&app, id, &b);
                send(&mut app, id, found);
            }
            let found = arrived(&app, id, &a);
            let sort = if already_found {
                let sort = apply_in_runtime(&mut app, id, found);
                act(&mut app);
                sort
            } else {
                act(&mut app);
                apply_in_runtime(&mut app, id, found)
            };
            settle(&mut app, sort);
            let current = viewer(&app, id).nav.current();
            let case = format!("{action}, found before: {already_found}");
            assert_eq!(current.ends_with("c.png"), stays, "{case}");
            assert_eq!(current == a, !stays, "{case}");
        }
    }
}

/// Handles `message` and returns the work it starts.
fn apply_in_runtime(
    app: &mut App,
    id: window::Id,
    message: impl Into<AppMessage>,
) -> Task<Envelope> {
    let runtime = runtime();
    let _context = runtime.enter();
    apply(app, Envelope::Win(id, message.into()))
}

#[test]
fn starring_in_another_window_does_not_move_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, _]) = list_at_c(dir.path());
    let early = image(dir.path(), "0.png");
    let other = second_window(&mut app, &early);
    send(&mut app, other, Message::Toggle);
    assert_eq!(names(&app, id), ["0.png", "c.png"]);
    assert_eq!(viewer(&app, id).nav.cursor(), 1);
    assert!(app.shared.favorites.contains(&a));
}

#[test]
fn turning_favorites_off_stops_a_list_that_is_opening() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let opening = apply_in_runtime(&mut app, id, Message::ToggleList);
    assert!(app.windows[&id].opening_since.is_some());
    let mut config = app.shared.config.clone();
    config.advanced.favorites.enabled = false;
    let task = update_app(&mut app, Envelope::ConfigReloaded(Box::new(config)));
    settle(&mut app, Task::batch([task, opening]));
    assert!(app.windows[&id].opening_since.is_none());
    assert!(viewer(&app, id).favorites.is_none());
}

#[test]
fn the_list_closes_even_if_its_folder_is_empty_or_gone() {
    for gone in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = image(dir.path(), "one/a.png");
        let b = image(dir.path(), "two/b.png");
        let (mut app, id) = window_at(dir.path(), &b, &[a]);
        send(&mut app, id, Message::ToggleList);
        std::fs::remove_file(&b).unwrap();
        if gone {
            std::fs::remove_dir(dir.path().join("two")).unwrap();
        }
        send(&mut app, id, Message::ToggleList);
        assert!(matches!(app.windows[&id].session, Session::Empty));
        assert!(app.windows[&id].opening_since.is_none());
    }
}

#[test]
fn a_file_renamed_and_then_starred_joins_the_open_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let x = image(dir.path(), "x.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let other = second_window(&mut app, &x);
    send(&mut app, id, Message::ToggleList);
    let y = dir.path().join("y.png");
    std::fs::rename(&x, &y).unwrap();
    let renamed = ModalMessage::RenameFinished(x, y, Ok(()), None);
    send(&mut app, other, renamed);
    send(&mut app, other, Message::Toggle);
    assert_eq!(names(&app, id), ["a.png", "y.png"]);
}

#[test]
fn a_deleted_favorite_that_is_restored_and_starred_joins_the_open_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone()]);
    send(&mut app, id, Message::ToggleList);
    std::fs::remove_file(&b).unwrap();
    let deleted = ModalMessage::DeleteFinished(b, Ok(()), None);
    send(&mut app, window::Id::unique(), deleted);
    assert_eq!(names(&app, id), ["a.png"]);
    let b = image(dir.path(), "b.png");
    let other = second_window(&mut app, &b);
    send(&mut app, other, Message::Toggle);
    assert_eq!(names(&app, id), ["a.png", "b.png"]);
}

#[test]
fn changes_while_the_list_is_opening_are_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c, d] = ["a.png", "b.png", "c.png", "d.png"].map(|name| image(dir.path(), name));
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone(), d.clone()]);
    let other = second_window(&mut app, &c);
    let dropped = second_window(&mut app, &d);
    let looked_for = app.shared.favorites.files().clone();
    let opening = apply_in_runtime(&mut app, id, Message::ToggleList);
    // It has seen the files, but the window hasn't heard of it.
    drop(opening);
    let found = Message::Found {
        opened: app.windows[&id].opening_since.unwrap(),
        files: vec![a, b.clone(), d],
        looked_for,
        display: app.shared.config.standard.display.clone(),
    };
    send(&mut app, other, Message::Toggle);
    send(&mut app, dropped, Message::Toggle);
    let z = dir.path().join("z.png");
    std::fs::rename(&b, &z).unwrap();
    let renamed = ModalMessage::RenameFinished(b, z, Ok(()), None);
    send(&mut app, window::Id::unique(), renamed);
    send(&mut app, id, found);
    assert_eq!(names(&app, id), ["a.png", "c.png", "z.png"]);
}

#[test]
fn a_list_whose_only_file_is_renamed_while_opening_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let opening = apply_in_runtime(&mut app, id, Message::ToggleList);
    let z = dir.path().join("z.png");
    std::fs::rename(&a, &z).unwrap();
    let renamed = ModalMessage::RenameFinished(a, z.clone(), Ok(()), None);
    send(&mut app, window::Id::unique(), renamed);
    settle(&mut app, opening);
    assert!(viewer(&app, id).favorites.is_some());
    assert_eq!(viewer(&app, id).nav.files(), [z]);
}

#[test]
fn another_spelling_of_a_path_is_the_same_favorite() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let mut spellings = vec![dir.path().join("sub/../a.png")];
    if cfg!(windows) {
        spellings.push(dir.path().join("A.PNG"));
    }
    for spelling in spellings {
        let text = format!("files = ['{}', '{}']", a.display(), spelling.display());
        let file = dir.path().join("favorites.toml");
        std::fs::write(&file, text).unwrap();
        let (mut app, id) = window_at(dir.path(), &spelling, std::slice::from_ref(&a));
        assert!(app.shared.favorites.contains(&spelling));
        send(&mut app, id, Message::ToggleList);
        assert_eq!(viewer(&app, id).nav.len(), 1, "{spelling:?}");
        send(&mut app, id, Message::Toggle);
        assert!(app.shared.favorites.files().is_empty());
        std::fs::remove_file(&file).unwrap();
    }
}

#[test]
fn the_rename_dialog_keeps_its_file_when_the_list_opens_behind_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let b = image(dir.path(), "b.png");
    let (mut app, id) = window_at(dir.path(), &b, std::slice::from_ref(&a));
    let opening = apply_in_runtime(&mut app, id, Message::ToggleList);
    send(&mut app, id, ModalMessage::RequestRename);
    send(&mut app, id, ModalMessage::RenameInput("new.png".into()));
    settle(&mut app, opening);
    assert_eq!(viewer(&app, id).nav.current(), a);
    send(&mut app, id, ModalMessage::CommitRename);
    assert!(a.exists() && !b.exists());
    assert_eq!(std::fs::read(dir.path().join("new.png")).unwrap(), b"b.png");
}

#[test]
fn a_place_that_answers_late_joins_the_open_list() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    let b = image(dir.path(), "two/b.png");
    let other = image(dir.path(), "other.png");
    let (mut app, id) = window_at(dir.path(), &other, &[a.clone(), b.clone()]);
    drop(apply_in_runtime(&mut app, id, Message::ToggleList));

    let (places, batches) = iced::futures::channel::mpsc::unbounded();
    let mut found = Box::pin(browse::find(
        app.windows[&id].opening_since.unwrap(),
        app.shared.favorites.files().clone(),
        batches,
        None,
        app.shared.config.standard.display.clone(),
    ));
    let runtime = runtime();
    places.unbounded_send(vec![b.clone()]).unwrap();
    let message = runtime.block_on(found.next()).unwrap();
    send(&mut app, id, message);
    assert_eq!(viewer(&app, id).nav.files(), std::slice::from_ref(&b));

    places.unbounded_send(vec![a.clone()]).unwrap();
    drop(places);
    let message = runtime.block_on(found.next()).unwrap();
    send(&mut app, id, message);
    assert_eq!(viewer(&app, id).nav.files(), [a, b]);
    assert!(runtime.block_on(found.next()).is_none());
}

/// A window browsing two favorites, at the first, with the menu open on the
/// thumbnail of the second.
fn menu_on_second(dir: &Path) -> (App, window::Id, [PathBuf; 2]) {
    use crate::app::ContextMenuMessage;
    let files = ["one/a.png", "two/b.png"].map(|name| image(dir, name));
    image(dir, "two/c.png");
    let (mut app, id) = window_at(dir, &files[0], &files);
    send(&mut app, id, Message::ToggleList);
    let target = Target::thumbnail(Source::Fs, files[1].clone());
    let _ = apply_in_runtime(&mut app, id, ContextMenuMessage::ShowFile(target));
    (app, id, files)
}

#[test]
fn the_menu_and_enter_open_the_folder_of_its_file() {
    for click in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, id, [_, b]) = menu_on_second(dir.path());
        if click {
            let mut ui = simulator(crate::app::view(&app, id));
            ui.click("Open folder").unwrap();
            let messages: Vec<_> = ui.into_messages().collect();
            for envelope in messages {
                let Envelope::Win(_, message) = envelope else {
                    panic!("{envelope:?}");
                };
                send(&mut app, id, message);
            }
        } else {
            send(&mut app, id, ModalMessage::Submit);
        }
        assert!(app.windows[&id].context_menu_pos.is_none());
        assert!(viewer(&app, id).favorites.is_none());
        assert_eq!(names(&app, id), ["b.png", "c.png"]);
        assert_eq!(viewer(&app, id).nav.current(), b);
    }
}

#[test]
fn a_star_acts_on_the_file_of_an_open_menu_but_the_footer_on_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, b]) = menu_on_second(dir.path());
    let _ = apply_in_runtime(&mut app, id, Message::Toggle);
    assert!(app.windows[&id].context_menu_pos.is_none());
    assert!(app.shared.favorites.contains(&a) && !app.shared.favorites.contains(&b));
    assert_eq!(toasts(&app, id), ["Removed from favorites"]);

    let (mut app, id, [a, b]) = menu_on_second(dir.path());
    let mut ui = simulator(footer_star(&app.windows[&id], &app.shared).unwrap());
    let _ = ui.click(star_glyph(true));
    let messages: Vec<_> = ui.into_messages().collect();
    assert_eq!(messages.len(), 1);
    for message in messages {
        let _ = apply_in_runtime(&mut app, id, message);
    }
    assert!(!app.shared.favorites.contains(&a) && app.shared.favorites.contains(&b));
}

#[test]
fn a_rename_that_only_changes_the_case_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "a.png");
    let (mut app, id) = window_at(dir.path(), &a, std::slice::from_ref(&a));
    let other = second_window(&mut app, &a);
    for id in [id, other] {
        send(&mut app, id, Message::ToggleList);
    }
    let used = app.windows.get_mut(&id).unwrap().viewer_mut().unwrap();
    used.rotation = 1;
    let new = dir.path().join("A.png");
    std::fs::rename(&a, &new).unwrap();
    let renamed = ModalMessage::RenameFinished(a, new.clone(), Ok(()), None);
    send(&mut app, id, renamed);
    assert_eq!(saved(dir.path()), std::slice::from_ref(&new));
    for id in [id, other] {
        assert_eq!(names(&app, id), ["A.png"]);
    }
    assert_eq!(viewer(&app, id).rotation, 1, "it shows the file already");
}

/// The gallery of two favorites, at the first, with the menu open on the second.
#[cfg(feature = "gallery")]
fn gallery_menu_on_second(dir: &Path) -> (App, window::Id, [PathBuf; 2]) {
    use crate::app::{ContextMenuMessage, GalleryMessage};
    let (mut app, id, files) = menu_on_second(dir);
    let _ = apply_in_runtime(&mut app, id, ContextMenuMessage::Dismiss);
    let _ = apply_in_runtime(&mut app, id, GalleryMessage::Toggle);
    let list = viewer(&app, id).gallery.as_ref().unwrap().list();
    let _ = apply_in_runtime(&mut app, id, GalleryMessage::Menu { list, index: 1 });
    assert_eq!(app.windows[&id].menu_file().unwrap().target.path, files[1]);
    (app, id, files)
}

#[cfg(feature = "gallery")]
#[test]
fn a_photo_in_the_gallery_leads_to_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [_, b]) = gallery_menu_on_second(dir.path());
    let mut ui = simulator(crate::app::view(&app, id));
    ui.click("Open folder").unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert_eq!(messages.len(), 1);
    let enter = Envelope::Win(id, ModalMessage::Submit.into());
    for message in [messages[0].clone(), enter] {
        let (mut app, id, _) = gallery_menu_on_second(dir.path());
        let Envelope::Win(_, message) = message else {
            panic!("{message:?}");
        };
        send(&mut app, id, message);
        assert!(!app.windows[&id].gallery_open());
        assert!(viewer(&app, id).favorites.is_none());
        assert_eq!(names(&app, id), ["b.png", "c.png"]);
        assert_eq!(viewer(&app, id).nav.current(), b);
    }
    // Without a menu there is no photo to go to.
    let _ = apply_in_runtime(&mut app, id, crate::app::ContextMenuMessage::Dismiss);
    send(&mut app, id, ModalMessage::Submit);
    assert!(app.windows[&id].gallery_open());
}

#[cfg(feature = "gallery")]
#[test]
fn a_star_in_the_gallery_needs_a_menu_and_is_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, b]) = gallery_menu_on_second(dir.path());
    let _ = apply_in_runtime(&mut app, id, Message::Toggle);
    assert!(app.shared.favorites.contains(&a) && !app.shared.favorites.contains(&b));
    let _ = apply_in_runtime(&mut app, id, Message::Toggle);
    assert!(app.shared.favorites.contains(&a) && !app.shared.favorites.contains(&b));
    assert_eq!(toasts(&app, id), ["Removed from favorites"]);
    // The footer has no star while the gallery is open, not even for the image
    // behind it.
    let list = viewer(&app, id).gallery.as_ref().unwrap().list();
    let menu = crate::app::GalleryMessage::Menu { list, index: 0 };
    let _ = apply_in_runtime(&mut app, id, menu);
    let _ = apply_in_runtime(&mut app, id, Message::Toggle);
    assert!(!app.shared.favorites.contains(&a));
    assert_eq!(toasts(&app, id).len(), 2);
    assert!(app.windows[&id].gallery_open());
}

#[cfg(feature = "gallery")]
#[test]
fn deleting_a_favorite_in_the_gallery_leaves_it_open() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id, [a, b]) = gallery_menu_on_second(dir.path());
    let _ = apply_in_runtime(&mut app, id, crate::app::ContextMenuMessage::Dismiss);
    let deleted = ModalMessage::DeleteFinished(a.clone(), Ok(()), None);
    send(&mut app, id, deleted);
    assert!(app.windows[&id].gallery_open());
    let gallery = viewer(&app, id).gallery.as_ref().unwrap();
    assert_eq!(*gallery.files, *std::slice::from_ref(&b));
    assert!(!app.shared.favorites.contains(&a));
    send(&mut app, id, ModalMessage::DeleteFinished(b, Ok(()), None));
    assert!(matches!(app.windows[&id].session, Session::Empty));
}

#[cfg(feature = "gallery")]
#[test]
fn the_gallery_keeps_to_the_list() {
    use crate::app::GalleryMessage;
    let dir = tempfile::tempdir().unwrap();
    let a = image(dir.path(), "one/a.png");
    let b = image(dir.path(), "two/b.png");
    let (mut app, id) = window_at(dir.path(), &a, &[a.clone(), b.clone()]);
    send(&mut app, id, Message::ToggleList);
    send(&mut app, id, GalleryMessage::Toggle);
    assert_eq!(crate::app::title(&app, id), "Favorites");

    send(&mut app, id, Message::Toggle);
    send(&mut app, id, Message::ToggleList);
    send(&mut app, id, ModalMessage::Submit);
    assert!(app.windows[&id].gallery_open());
    assert!(viewer(&app, id).favorites.is_some());
    assert!(app.shared.favorites.contains(&a));

    // Deleted in another window.
    let other = second_window(&mut app, &a);
    let deleted = ModalMessage::DeleteFinished(a, Ok(()), None);
    send(&mut app, other, deleted);
    let gallery = viewer(&app, id).gallery.as_ref().unwrap();
    assert_eq!(*gallery.files, [b]);
}
