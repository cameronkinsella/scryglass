use iced::widget::text;
use iced::window;
use iced_test::simulator;

use super::*;
use crate::app::state::Session;
use crate::app::test_support::{TestApp, empty_app, into_app, viewing_app};
use crate::app::{App, Envelope, Modal, ModalMessage, update as app_update, view as app_view};
use crate::components::toolbar::OpenMenu;
use crate::media::archive::ArchiveIndex;

fn enabled(mut app: TestApp) -> TestApp {
    app.shared.config.advanced.folder_panel.enabled = true;
    app
}

/// `trips` with two folders of images, an archive, and an empty folder.
struct Trips {
    dir: tempfile::TempDir,
}

impl Trips {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let trips = Self { dir };
        for folder in ["alps", "empty", "iceland"] {
            std::fs::create_dir(trips.path(folder)).unwrap();
        }
        for image in ["alps/1.png", "iceland/1.png", "iceland/2.png"] {
            std::fs::write(trips.path(image), []).unwrap();
        }
        for archive in ["iceland/aurora.zip", "iceland/drone.zip"] {
            let file = std::fs::File::create(trips.path(archive)).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("inside.png", options).unwrap();
            zip.finish().unwrap();
        }
        trips
    }

    fn path(&self, name: &str) -> PathBuf {
        let mut path = absolute(self.dir.path()).unwrap();
        path.extend(name.split('/'));
        path
    }

    fn archive(&self, name: &str) -> Source {
        Source::Archive(Arc::new(ArchiveIndex::open(&self.path(name)).unwrap()))
    }

    fn viewing(&self, image: &str) -> TestApp {
        let folder = self.path(image).parent().unwrap().to_owned();
        let files = crate::nav::scan_directory(&folder).unwrap();
        let mut app = enabled(empty_app());
        let nav = crate::nav::Nav::new(files, &self.path(image)).unwrap();
        let viewer = Viewer::new(nav, Source::Fs, crate::anim::AnimPlayer::new());
        app.window.session = Session::Viewing(Box::new(viewer));
        app
    }
}

/// Run a task to its end and feed what it sends back in, except for results
/// that only load images.
async fn settle(app: &mut TestApp, task: Task<AppMessage>) {
    use iced::futures::StreamExt;
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return;
    };
    let mut messages = Vec::new();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            messages.push(message);
        }
    }
    for message in messages {
        let next = match message {
            AppMessage::FolderPanel(message) => update(&mut app.window, &mut app.shared, message),
            AppMessage::Open(message) => open::update(&mut app.window, &mut app.shared, message),
            _ => continue,
        };
        // An opened viewer starts endless work of its own.
        if app.window.opening_since.is_some() || app.window.folder_panel.is_open() {
            Box::pin(settle(app, next)).await;
        }
    }
}

async fn send(app: &mut TestApp, message: Message) {
    let task = update(&mut app.window, &mut app.shared, message);
    settle(app, task).await;
}

async fn keys(app: &mut TestApp, keys: &[Key]) {
    for key in keys {
        send(app, Message::Key(*key)).await;
    }
}

fn panel(app: &TestApp) -> &Panel {
    app.window.folder_panel.open.as_deref().unwrap()
}

fn selected(app: &TestApp) -> PathBuf {
    panel(app).path(panel(app).selected).unwrap()
}

fn current(app: &TestApp) -> &Path {
    app.viewer().unwrap().nav.current()
}

#[tokio::test]
async fn opens_on_the_folder_of_the_image() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    assert_eq!(panel(&app).dir, trips.path("alps"));
    assert!(panel(&app).rows.is_empty());
    keys(&mut app, &[Key::GoUp]).await;
    assert_eq!(selected(&app), trips.path("alps"));
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

#[tokio::test]
async fn enter_opens_the_selected_folder() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Down, Key::Down]).await;
    assert_eq!(selected(&app), trips.path("iceland"));
    keys(&mut app, &[Key::Open]).await;
    assert_eq!(current(&app), trips.path("iceland/1.png"));
    assert!(!app.window.folder_panel.is_open());
}

#[tokio::test]
async fn an_archive_leads_back_to_the_image_it_was_opened_from() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::Open]).await;
    assert!(!app.viewer().unwrap().is_fs());

    // On to a second archive, which keeps the way back.
    send(&mut app, Message::Show).await;
    assert_eq!(selected(&app), trips.path("iceland/aurora.zip"));
    keys(&mut app, &[Key::Down, Key::Open]).await;

    send(&mut app, Message::Toggle).await;
    assert_eq!(panel(&app).dir, trips.path("iceland"));
    assert_eq!(selected(&app), trips.path("iceland/drone.zip"));
    keys(&mut app, &[Key::GoUp]).await;
    assert_eq!(selected(&app), trips.path("iceland"));
    keys(&mut app, &[Key::Open]).await;
    assert_eq!(current(&app), trips.path("iceland/2.png"));
    assert_eq!(app.window.folder_panel.came_from, None);
}

#[tokio::test]
async fn an_image_deleted_meanwhile_leads_back_to_its_folder() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::Open]).await;
    std::fs::remove_file(trips.path("iceland/2.png")).unwrap();
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Open]).await;
    assert_eq!(current(&app), trips.path("iceland/1.png"));
}

#[tokio::test]
async fn a_folder_in_the_path_lists_it_and_keeps_the_image() {
    let trips = Trips::new();
    std::fs::create_dir_all(trips.path("alps/huts/west")).unwrap();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::LookInside, Key::LookInside]).await;
    assert_eq!(panel(&app).dir, trips.path("alps/huts/west"));
    let above = trips.path("alps").parent().unwrap().to_owned();
    send(&mut app, Message::GoUpTo(above.clone())).await;
    assert_eq!(panel(&app).dir, above);
    assert_eq!(selected(&app), trips.path("alps"));
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

#[tokio::test]
async fn a_folder_without_images_keeps_the_panel_and_the_image() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Down]).await;
    assert_eq!(selected(&app), trips.path("empty"));
    let task = update(&mut app.window, &mut app.shared, Message::Key(Key::Open));
    settle(&mut app, task).await;
    assert_eq!(app.window.toasts.len(), 1);
    assert_eq!(selected(&app), trips.path("empty"));
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

#[tokio::test]
async fn choosing_what_is_already_open_only_closes_the_panel() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Open]).await;
    assert!(!app.window.folder_panel.is_open());
    assert_eq!(app.window.opening_since, None);
    assert_eq!(current(&app), trips.path("iceland/2.png"));
}

#[tokio::test]
async fn a_file_opened_another_way_closes_the_panel() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    let dropped = OpenMessage::FileDialogResult(Some(trips.path("iceland/aurora.zip")));
    let task = open::update(&mut app.window, &mut app.shared, dropped);
    settle(&mut app, task).await;
    assert!(!app.window.folder_panel.is_open());
    let came_from = app.window.folder_panel.came_from.clone();
    assert_eq!(came_from, Some(trips.path("alps/1.png")));
}

#[test]
fn it_opens_only_over_an_image() {
    let mut nothing_open = enabled(empty_app());
    let _ = update(
        &mut nothing_open.window,
        &mut nothing_open.shared,
        Message::Show,
    );
    assert!(!nothing_open.window.folder_panel.is_open());

    let mut dialog = enabled(viewing_app(&["pics/a.png"], 0));
    let target = dialog.window.current_target().unwrap();
    dialog.window.modal = Some(Modal::ConfirmDelete(target));
    let _ = update(&mut dialog.window, &mut dialog.shared, Message::Show);
    assert!(!dialog.window.folder_panel.is_open());
}

#[tokio::test]
async fn it_replaces_other_overlays_and_toggles() {
    let mut app = enabled(viewing_app(&["pics/a.png"], 0));
    // The shortcut doesn't need the toolbar button.
    app.shared.config.standard.chrome.folder_button = false;
    app.window.help_open = true;
    app.window.zoom_slider_open = true;
    let _ = update(&mut app.window, &mut app.shared, Message::Show);
    assert!(app.window.folder_panel.is_open());
    assert!(!app.window.help_open && !app.window.zoom_slider_open);
    let _ = update(&mut app.window, &mut app.shared, Message::Toggle);
    assert!(!app.window.folder_panel.is_open());
}

#[test]
fn nothing_is_remembered_while_it_is_off() {
    let mut app = viewing_app(&["pics/a.png"], 0);
    let trips = Trips::new();
    on_open(
        &mut app.window,
        &app.shared,
        &trips.archive("iceland/drone.zip"),
    );
    assert_eq!(app.window.folder_panel.came_from, None);
}

#[tokio::test]
async fn turning_it_off_closes_it() {
    let (mut app, id) = into_app(enabled(viewing_app(&["pics/a.png"], 0)));
    let show = Envelope::Win(id, AppMessage::FolderPanel(Message::Show));
    let _ = app_update(&mut app, show);
    assert!(app.windows[&id].folder_panel.is_open());
    let mut config = app.shared.config.clone();
    config.advanced.folder_panel.enabled = false;
    let _ = app_update(&mut app, Envelope::ConfigReloaded(Box::new(config)));
    assert!(!app.windows[&id].folder_panel.is_open());
}

#[tokio::test]
async fn shortcuts_that_slip_past_the_filter_do_nothing() {
    let (mut app, id) = into_app(enabled(viewing_app(&["pics/a.png", "pics/b.png"], 0)));
    let mut send = |message: AppMessage| {
        let _ = app_update(&mut app, Envelope::Win(id, message));
        let win = &app.windows[&id];
        let cursor = win.viewer().unwrap().nav.cursor();
        (win.folder_panel.is_open(), cursor, win.modal.is_some())
    };
    let open = (true, 0, false);
    assert_eq!(send(AppMessage::FolderPanel(Message::Show)), open);
    assert_eq!(send(AppMessage::Viewer(ViewerMessage::Next)), open);
    assert_eq!(send(AppMessage::Modal(ModalMessage::RequestRename)), open);
    assert_eq!(
        send(AppMessage::Viewer(ViewerMessage::ToggleFullscreen)),
        open
    );
    assert!(app.windows[&id].fullscreen);
}

#[tokio::test]
async fn a_toolbar_menu_takes_the_place_of_the_panel() {
    let (mut app, id) = into_app(enabled(viewing_app(&["pics/a.png"], 0)));
    let show = AppMessage::FolderPanel(Message::Show);
    let menu = AppMessage::Toolbar(ToolbarMessage::ToggleFileMenu);
    let _ = app_update(&mut app, Envelope::Win(id, show.clone()));
    let _ = app_update(&mut app, Envelope::Win(id, menu));
    assert!(!app.windows[&id].folder_panel.is_open());
    assert!(app.windows[&id].open_menu.is_some());
    // And the other way around.
    let _ = app_update(&mut app, Envelope::Win(id, show));
    assert!(app.windows[&id].folder_panel.is_open());
    assert!(app.windows[&id].open_menu.is_none());
}

#[test]
fn the_shortcut_does_nothing_at_all_while_it_is_off() {
    let (mut app, id) = into_app(viewing_app(&["pics/a.png"], 0));
    let press = |app: &mut App| {
        app.windows.get_mut(&id).unwrap().open_menu = Some(OpenMenu::File);
        let _ = app_update(app, Envelope::Win(id, shortcut().unwrap()));
        let win = &app.windows[&id];
        (win.folder_panel.is_open(), win.open_menu.is_some())
    };
    assert_eq!(press(&mut app), (false, true));
    app.shared.config.advanced.folder_panel.enabled = true;
    assert_eq!(press(&mut app), (true, false));
}

#[test]
fn only_what_arrives_by_itself_is_passive() {
    assert!(Message::Listed("pics".into(), Err(String::new())).is_passive());
    assert!(Message::Scrolled(0.0).is_passive());
    assert!(!Message::Show.is_passive());
}

/// The window with the panel open on a made-up folder.
fn shown(names: &[&str]) -> (App, window::Id) {
    let mut app = enabled(viewing_app(&["/pics/iceland/a.png"], 0));
    let dir = absolute(Path::new("/pics")).unwrap();
    let (mut panel, _) = Panel::open(dir.clone(), None, false);
    let entry = |name: &&str| Entry::new(name.into(), name.ends_with(".zip"));
    panel.listed(&dir, Ok(names.iter().map(entry).collect()));
    app.window.folder_panel.open = Some(Box::new(panel));
    into_app(app)
}

fn open_panel(app: &mut App, id: window::Id) -> &mut Panel {
    let win = app.windows.get_mut(&id).unwrap();
    win.folder_panel.open.as_deref_mut().unwrap()
}

#[tokio::test]
async fn the_panel_shows_its_folder_and_entries() {
    let (app, id) = shown(&["alps", "iceland", "b.zip"]);
    let mut ui = simulator(app_view(&app, id));
    for text in ["pics", "alps", "b.zip", "open now", "Esc close"] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
}

/// What the panel is sent by a click on the window at this point.
fn click_at(app: &App, id: window::Id, x: f32, y: f32) -> Vec<Message> {
    let mut ui = simulator(app_view(app, id));
    ui.point_at(iced::Point::new(x, y));
    ui.simulate(iced_test::simulator::click());
    let of_panel = |envelope| match envelope {
        Envelope::Win(_, AppMessage::FolderPanel(message)) => Some(message),
        _ => None,
    };
    ui.into_messages().filter_map(of_panel).collect()
}

/// The middle of this row in the simulated window, 1024 wide.
fn row_y(row: usize) -> f32 {
    crate::app::TOOLBAR_HEIGHT + 18.0 + 1.0 + 46.0 + 36.0 + 36.0 * row as f32 + 17.0
}

#[tokio::test]
async fn clicks_do_what_the_keys_do() {
    let (mut app, id) = shown(&["alps", "iceland", "b.zip"]);
    app.windows.get_mut(&id).unwrap().window_size.width = 1024.0;
    let sent = |x, y| click_at(&app, id, x, y);
    let row = sent(400.0, row_y(2));
    assert!(matches!(row[..], [Message::OpenRow(2)]), "{row:?}");
    let arrow = sent(730.0, row_y(1));
    assert!(matches!(arrow[..], [Message::LookInside(1)]), "{arrow:?}");
    let gap = sent(400.0, row_y(0) + 18.0);
    assert!(gap.is_empty(), "{gap:?}");
    let toolbar = sent(980.0, 15.0);
    assert!(matches!(toolbar[..], [Message::Toggle]), "{toolbar:?}");
    let beside = sent(10.0, 300.0);
    assert!(
        matches!(beside[..], [Message::Key(Key::Close)]),
        "{beside:?}"
    );
    let filter = sent(500.0, 70.0);
    assert!(filter.is_empty(), "{filter:?}");
}

#[tokio::test]
async fn rows_keep_their_place_in_a_long_list() {
    let names: Vec<String> = (0..1000).map(|row| format!("row {row}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut app, id) = shown(&names);
    let height = view::list_height(&app.windows[&id], &app.shared);
    for row in [0, 500, 999] {
        let panel = open_panel(&mut app, id);
        panel.selected = row;
        panel.scroll = panel.scroll_to_selected(height);
        let top = row as f32 * 36.0 - panel.scroll;
        assert!(top >= 0.0 && top + 34.0 <= height, "{row}: {top}");

        // The simulated list itself isn't scrolled.
        let mut ui = simulator(app_view(&app, id));
        let middle = ui.find(names[row]).unwrap().bounds().center_y();
        assert!((middle - row_y(row)).abs() < 0.5, "{row}: {middle}");
    }
    // The last row ends where the list does.
    assert_eq!(
        open_panel(&mut app, id).scroll,
        1000.0 * 36.0 - 2.0 - height
    );
}

#[tokio::test]
async fn an_empty_list_says_why() {
    let (mut app, id) = shown(&["alps"]);
    open_panel(&mut app, id).set_filter("x".into());
    let mut ui = simulator(app_view(&app, id));
    assert!(ui.find("No matches").is_ok());
    assert!(ui.find("0 of 1").is_ok());
    drop(ui);

    let (app, id) = shown(&[]);
    let mut ui = simulator(app_view(&app, id));
    assert!(ui.find("No folders or archives in here").is_ok());
    drop(ui);

    let (mut app, id) = shown(&["alps"]);
    let _ = open_panel(&mut app, id).look_into(0);
    let dir = open_panel(&mut app, id).dir.clone();
    open_panel(&mut app, id).listed(&dir, Err("denied".into()));
    let mut ui = simulator(app_view(&app, id));
    assert!(ui.find("Couldn't read this folder: denied").is_ok());
}

#[tokio::test]
async fn long_names_stay_on_their_row() {
    let long = "a very long name ".repeat(12);
    let (app, id) = shown(&[&long]);
    let mut ui = simulator(app_view(&app, id));
    let shortened = view::ellipsize(&long, 14.0, 300.0);
    assert!(shortened.starts_with("a very") && shortened.ends_with('…'));
    assert!(crate::ui::text_width(&shortened, 14.0) <= 300.0);
    assert!(ui.find(long.as_str()).is_err());
}

#[tokio::test]
async fn every_folder_in_the_path_can_be_clicked_but_the_last() {
    let (mut app, id) = shown(&["day 1"]);
    let dir = absolute(Path::new("/pics/trips/iceland")).unwrap();
    let open = &mut app.windows.get_mut(&id).unwrap().folder_panel.open;
    *open = Some(Box::new(Panel::open(dir.clone(), None, false).0));
    let click = |name: &str| {
        let mut ui = simulator(app_view(&app, id));
        ui.click(name).unwrap();
        ui.into_messages().find_map(|envelope| match envelope {
            Envelope::Win(_, AppMessage::FolderPanel(Message::GoUpTo(dir))) => Some(dir),
            _ => None,
        })
    };
    assert_eq!(click("trips").as_deref(), dir.parent());
    let root = dir.ancestors().last().unwrap();
    assert_eq!(click(&display_name(root)).as_deref(), Some(root));
}

/// The window with the panel on `dir`, before it has been read.
fn reading(dir: &Path) -> (App, window::Id) {
    let (mut app, id) = shown(&[]);
    *open_panel(&mut app, id) = Panel::open(dir.to_path_buf(), None, false).0;
    (app, id)
}

#[tokio::test]
async fn the_ellipsis_goes_to_the_nearest_folder_it_hides() {
    let long = "a very long name ".repeat(12);
    let long = long.trim();
    let root = absolute(Path::new("/")).unwrap();
    // Below the root, one folder is hidden and then several.
    for (nearest, shown) in [
        ("pictures".to_owned(), long),
        ("pictures/trips".to_owned(), long),
        (long.to_owned(), "iceland"),
        (format!("pictures/{long}"), "iceland/day 1"),
    ] {
        let nearest = root.join(nearest);
        let (app, id) = reading(&nearest.join(shown));
        // Without the footer, where an ellipsis stands for an unknown size.
        let mut ui = simulator(view(&app.windows[&id], &app.shared));
        ui.click("…").unwrap();
        let sent = ui.into_messages().find_map(|message| match message {
            AppMessage::FolderPanel(Message::GoUpTo(dir)) => Some(dir),
            _ => None,
        });
        assert_eq!(sent, Some(nearest));
    }
}

#[tokio::test]
async fn a_server_says_that_it_is_connecting_or_failed() {
    let server = Path::new(r"\\TrueNAS");
    let (mut app, id) = reading(server);
    let mut ui = simulator(app_view(&app, id));
    assert!(ui.find("Connecting to TrueNAS…").is_ok());
    drop(ui);
    open_panel(&mut app, id).listed(server, Err("asleep".into()));
    let mut ui = simulator(app_view(&app, id));
    assert!(ui.find("Couldn't connect to TrueNAS: asleep").is_ok());
}

#[cfg(windows)]
#[tokio::test]
async fn the_drives_are_one_click_away() {
    let (mut app, id) = reading(Path::new(r"\\TrueNAS\art"));
    app.windows.get_mut(&id).unwrap().window_size.width = 1024.0;
    // The icon, at the left end of the path.
    let left = (1024.0 - 480.0) / 2.0;
    let sent = click_at(&app, id, left + 21.0, row_y(0) - 17.0 - 18.0);
    let [Message::GoUpTo(drives)] = &sent[..] else {
        panic!("{sent:?}");
    };
    assert!(places::is_drives(drives));
}

#[cfg(windows)]
#[tokio::test]
async fn a_drive_is_looked_into_instead_of_opened() {
    let mut app = enabled(viewing_app(&["/pics/a.png"], 0));
    for message in [Message::OpenRow(0), Message::Key(Key::Open)] {
        let (mut panel, _) = Panel::open(places::drives(), None, false);
        panel.listed(Path::new(""), Ok([Entry::new("Q:\\".into(), false)].into()));
        app.window.folder_panel.open = Some(Box::new(panel));
        let _ = update(&mut app.window, &mut app.shared, message);
        assert_eq!(super::tests::panel(&app).dir, Path::new("Q:\\"));
        assert_eq!(app.window.opening_since, None);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn only_rows_in_the_drive_list_have_no_arrow() {
    let (mut app, id) = shown(&[]);
    app.windows.get_mut(&id).unwrap().window_size.width = 1024.0;
    let names = |dir: &str| match dir {
        "" => ["Q:\\", r"\\nas"],
        _ => ["art", "music"],
    };
    for (dir, has_arrow) in [("", false), (r"\\nas", true), (r"Q:\pics", true)] {
        let (mut panel, _) = Panel::open(dir.into(), None, false);
        let entries = names(dir).map(|name| Entry::new(name.into(), false));
        panel.listed(Path::new(dir), Ok(entries.into()));
        let win = app.windows.get_mut(&id).unwrap();
        win.folder_panel.open = Some(Box::new(panel));
        for row in 0..2 {
            // Where the arrow of a folder is, and the middle of the row.
            let [end, middle] = [730.0, 512.0].map(|x| click_at(&app, id, x, row_y(row)));
            let looks_inside = matches!(end[..], [Message::LookInside(sent)] if sent == row);
            let opens = matches!(end[..], [Message::OpenRow(sent)] if sent == row);
            assert_eq!(
                (looks_inside, opens),
                (has_arrow, !has_arrow),
                "{dir:?}: {end:?}"
            );
            assert!(matches!(middle[..], [Message::OpenRow(sent)] if sent == row));
        }
    }
}

#[test]
fn a_path_that_is_too_long_loses_its_top_folders() {
    let dir = absolute(Path::new("/pictures/trips/iceland")).unwrap();
    let names = |width| {
        let (parents, name) = view::crumbs(&dir, width);
        let mut names: Vec<_> = parents.iter().map(|dir| display_name(dir)).collect();
        names.push(name);
        names
    };
    let all = names(f32::INFINITY);
    assert_eq!(all[1..], ["pictures", "trips", "iceland"]);

    // The padding of each name and the arrows between them.
    let width = |names: &[&str]| {
        let widths = names.iter().map(|name| crate::ui::text_width(name, 13.0));
        widths.sum::<f32>() + 12.0 * names.len() as f32 + 10.0 * (names.len() - 1) as f32
    };
    let everything: Vec<&str> = all.iter().map(String::as_str).collect();
    assert_eq!(names(width(&everything)), all);
    assert_ne!(names(width(&everything) - 1.0), all);
    let room = width(&["…", "trips", "iceland"]);
    assert_eq!(names(room), ["trips", "iceland"]);
    assert_eq!(names(room - 1.0), ["iceland"]);
    let cut = names(70.0);
    assert!(cut.len() == 1 && cut[0].ends_with('…'), "{cut:?}");
}

#[test]
fn a_root_has_a_short_name_and_nothing_above_it() {
    let (path, name) = if cfg!(windows) {
        ("C:\\", "C:")
    } else {
        ("/", "/")
    };
    assert_eq!(
        view::crumbs(Path::new(path), 300.0),
        (Vec::new(), name.to_owned())
    );
}

#[test]
fn keys_that_do_not_fit_are_left_out_whole() {
    let all = view::key_labels(f32::INFINITY);
    assert_eq!(all.len(), 5);
    let width = |labels: &[String]| {
        let labels = labels.iter();
        labels.fold(-18.0, |sum, label| {
            sum + crate::ui::text_width(label, 13.0) + 18.0
        })
    };
    assert_eq!(view::key_labels(width(&all)), all);
    assert_eq!(view::key_labels(width(&all) - 1.0), all[..4]);
    assert_eq!(view::key_labels(width(&all[..2])), all[..2]);
}

#[test]
fn the_list_shrinks_with_the_window() {
    let mut app = enabled(empty_app());
    app.window.window_size.height = 1000.0;
    let tall = view::list_height(&app.window, &app.shared);
    app.window.window_size.height = 420.0;
    let short = view::list_height(&app.window, &app.shared);
    assert_eq!(tall, 286.0);
    assert!((100.0..286.0).contains(&short), "{short}");
    app.window.fullscreen = true;
    assert_eq!(view::list_height(&app.window, &app.shared), short + 30.0);
}

#[test]
fn the_toolbar_button_names_what_is_open() {
    let mut app = enabled(viewing_app(&["pics/iceland/a.png"], 0));
    let button = |app: &TestApp, name: &str| {
        let menus = text("menus").into();
        let mut ui = simulator(beside_menus(menus, &app.window, &app.shared));
        ui.find(name).is_ok()
    };
    assert!(button(&app, "iceland"));
    app.viewer_mut().unwrap().source = Trips::new().archive("iceland/aurora.zip");
    assert!(button(&app, "aurora.zip"));
    app.shared.config.standard.chrome.folder_button = false;
    assert!(!button(&app, "aurora.zip"));
    app.shared.config.standard.chrome.folder_button = true;
    app.shared.config.advanced.folder_panel.enabled = false;
    assert!(!button(&app, "aurora.zip"));
}

#[test]
fn the_toolbar_button_does_not_make_the_toolbar_taller() {
    let mut heights = Vec::new();
    for enabled in [false, true] {
        let mut app = viewing_app(&["pics/iceland/a.png"], 0);
        app.shared.config.advanced.folder_panel.enabled = enabled;
        let bar = crate::components::toolbar::view(&app.window, &app.shared);
        let below = text("below");
        let mut ui = simulator(iced::widget::column![bar, below]);
        heights.push(ui.find("below").unwrap().bounds().y);
    }
    assert_eq!(heights[0], heights[1]);
}
