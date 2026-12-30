use iced::widget::text;
use iced::{Point, Rectangle, window};
use iced_test::selector::Candidate;
use iced_test::{Simulator, simulator};

use super::panel::{ROW_HEIGHT, rows_height};
use super::reader::Entry;
use super::*;
use crate::app::state::Session;
use crate::app::test_support::{TestApp, empty_app, into_app, tip_at, viewing_app};
use crate::app::{App, Envelope, Modal, ModalMessage, update as app_update, view as app_view};
use crate::components::toolbar::OpenMenu;
use crate::media::archive::ArchiveIndex;
use crate::ui::cut_name::CutName;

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
            AppMessage::Favorites(message) => {
                crate::components::favorites::update(&mut app.window, &mut app.shared, message)
            }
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
    panel(app).path(panel(app).selected.unwrap()).unwrap()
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
    assert_eq!(panel(&app).selected, None);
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

#[cfg(feature = "gallery")]
#[tokio::test]
async fn opening_a_folder_over_the_gallery_shows_its_image() {
    use crate::components::gallery;
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    let _ = gallery::update(&mut app.window, &mut app.shared, gallery::Message::Toggle);
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Down]).await;
    assert!(app.window.gallery_open());
    keys(&mut app, &[Key::Down, Key::Open]).await;
    assert_eq!(current(&app), trips.path("iceland/1.png"));
    assert!(!app.window.gallery_open());
}

#[tokio::test]
async fn an_archive_leads_back_to_the_image_it_was_opened_from() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::Down, Key::Open]).await;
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
    keys(&mut app, &[Key::Down, Key::Open]).await;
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
    for _ in 0..2 {
        keys(&mut app, &[Key::Down, Key::LookInside]).await;
    }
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
    panel.listed(&dir, Ok(contents(names)));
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

fn simulate(app: &App, id: window::Id) -> Simulator<'_, Envelope> {
    let size = app.windows[&id].window_size;
    Simulator::with_size(Default::default(), size, app_view(app, id))
}

/// Where this text or icon first is in the window.
fn place(app: &App, id: window::Id, text: &str) -> Rectangle {
    simulate(app, id).find(text).expect(text).bounds()
}

/// Where this icon is in the row that says `text`.
fn icon(app: &App, id: window::Id, icon: &str, text: &str) -> Rectangle {
    let y = place(app, id, text).center_y();
    let mut ui = simulate(app, id);
    let found = ui.find(|candidate: Candidate<'_>| match candidate {
        Candidate::Text {
            content, bounds, ..
        } if content == icon && bounds.y < y && y < bounds.y + bounds.height => Some(bounds),
        _ => None,
    });
    found.unwrap()
}

/// Characters of the icon font.
const ARROW: &str = "\u{F285}";
const CHEVRON: &str = "\u{F282}";
const HDD: &str = "\u{F412}";

/// What the panel is sent by a click on the window at this point.
fn click_at(app: &App, id: window::Id, at: Point) -> Vec<Message> {
    let mut ui = simulate(app, id);
    ui.point_at(at);
    ui.simulate(iced_test::simulator::click());
    let of_panel = |envelope| match envelope {
        Envelope::Win(_, AppMessage::FolderPanel(message)) => Some(message),
        _ => None,
    };
    ui.into_messages().filter_map(of_panel).collect()
}

#[tokio::test]
async fn clicks_do_what_the_keys_do() {
    let (app, id) = shown(&["alps", "etna", "b.zip"]);
    let sent = |at| click_at(&app, id, at);
    let row = sent(place(&app, id, "b.zip").center());
    assert!(matches!(row[..], [Message::OpenRow(2)]), "{row:?}");
    let arrow = sent(icon(&app, id, ARROW, "etna").center());
    assert!(matches!(arrow[..], [Message::LookInside(1)]), "{arrow:?}");
    let [first, second] = ["alps", "etna"].map(|name| place(&app, id, name).center());
    let gap = sent(Point::new(first.x, (first.y + second.y) / 2.0));
    assert!(gap.is_empty(), "{gap:?}");
    let toolbar = sent(place(&app, id, CHEVRON).center());
    assert!(matches!(toolbar[..], [Message::Toggle]), "{toolbar:?}");
    let beside = sent(Point::new(1.0, first.y));
    assert!(
        matches!(beside[..], [Message::Key(Key::Close)]),
        "{beside:?}"
    );
    let mut ui = simulate(&app, id);
    let filter = ui.find(|candidate: Candidate<'_>| match candidate {
        Candidate::TextInput { bounds, .. } => Some(bounds),
        _ => None,
    });
    let filter = sent(filter.unwrap().center());
    assert!(filter.is_empty(), "{filter:?}");
}

#[tokio::test]
async fn rows_keep_their_place_in_a_long_list() {
    let names: Vec<String> = (0..1000).map(|row| format!("row {row}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut app, id) = shown(&names);
    let height = view::list_height(&app.windows[&id], &app.shared);
    let first = place(&app, id, "row 0").center_y();
    for row in [0, 500, 999] {
        let panel = open_panel(&mut app, id);
        panel.selected = Some(row);
        panel.scroll = panel.scroll_to_selected(height);
        let top = row as f32 * ROW_STEP;
        let visible = panel.scroll..=panel.scroll + height - ROW_HEIGHT;
        assert!(visible.contains(&top), "{row}: {visible:?}");

        // The simulated list itself isn't scrolled.
        let middle = place(&app, id, names[row]).center_y();
        assert!((middle - first - top).abs() < 0.5, "{row}: {middle}");
    }
    // The last row ends where the list does.
    assert_eq!(open_panel(&mut app, id).scroll, rows_height(1000) - height);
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

/// How wide and tall the text of the tooltip is at this point of the window.
fn tip(app: &App, id: window::Id, at: Point) -> Option<(f32, f32)> {
    let size = app.windows[&id].window_size;
    let bounds = tip_at(app_view(app, id), size, at)?;
    let inside = bounds.x >= 0.0 && bounds.x + bounds.width <= size.width;
    assert!(inside, "{bounds:?}");
    Some((bounds.width, bounds.height))
}

/// Whether a tooltip this wide shows `text` on one line and nothing else.
fn shows_only(tip: Option<(f32, f32)>, text: &str) -> bool {
    // A line of 13 is 16.9 tall, and widths are rounded up.
    tip.is_some_and(|(width, height)| {
        height < 20.0 && (width - crate::ui::text_width(text, 13.0)).abs() < 2.5
    })
}

/// A name just too wide for `width` at this text `size`, whatever the font.
fn just_too_wide(width: f32, size: f32) -> String {
    let mut name = String::new();
    let mut letters = "too-long-".chars().cycle();
    while crate::ui::text_width(&name, size) <= width {
        name.extend(letters.next());
    }
    name
}

#[tokio::test]
async fn only_a_shortened_name_in_the_list_has_a_tooltip() {
    // The room in a row of this window, which is less than a tooltip has.
    let long = &just_too_wide(283.0, 14.0);
    let (mut app, id) = shown(&[long, "short"]);
    // Narrow enough for the row to cut it.
    app.windows.get_mut(&id).unwrap().window_size.width = 400.0;
    assert!(simulate(&app, id).find(long.as_str()).is_err());

    let fits = place(&app, id, "short");
    let arrow = icon(&app, id, ARROW, "short");
    let (middle, y) = ((fits.x + arrow.x) / 2.0, fits.center_y());
    let first = |x| Point::new(x, y - ROW_STEP);
    // Both ends of the name and its middle.
    for x in [fits.x, middle, arrow.x - 20.0] {
        let tip = tip(&app, id, first(x));
        assert!(shows_only(tip, long), "{x}: {tip:?}");
    }
    assert_eq!(tip(&app, id, first(arrow.center_x())), None, "the arrow");
    assert_eq!(tip(&app, id, Point::new(middle, y)), None, "fits");
}

#[tokio::test]
async fn only_a_shortened_name_above_the_list_has_a_tooltip() {
    let long = "a very long name ".repeat(12);
    let folders = [(long.trim(), true), ("etna", false)];
    for (name, has_tip) in folders {
        let dir = absolute(Path::new("/")).unwrap().join(name);
        let (app, id) = reading(&dir);
        // A cut name isn't found as text, but it reaches across the middle.
        let middle = app.windows[&id].window_size.width / 2.0;
        let mut ui = simulate(&app, id);
        let x = ui
            .find(name)
            .map_or(middle, |text| text.bounds().center_x());
        drop(ui);
        let tip = tip(&app, id, Point::new(x, place(&app, id, "Open").center_y()));
        assert_eq!(tip.is_some(), has_tip, "{name}");
        // It wraps.
        assert!(tip.is_none_or(|(_, height)| height > 40.0), "{tip:?}");
    }
}

#[tokio::test]
async fn the_toolbar_button_adds_a_shortened_name_to_its_tooltip() {
    let usual = "Browse folders (B)";
    let long = &just_too_wide(240.0, 13.0);
    for (folder, lines) in [("iceland", 1.0), (long, 2.0)] {
        let image = format!("/pics/{folder}/a.png");
        let (app, id) = into_app(enabled(viewing_app(&[&image], 0)));
        let tip = tip(&app, id, place(&app, id, CHEVRON).center());
        let (width, height) = tip.unwrap();
        assert!((height - 16.9 * lines).abs() < 1.0, "{folder}: {height}");
        let widest = if lines > 1.0 { long } else { usual };
        let expected = crate::ui::text_width(widest, 13.0);
        assert!((width - expected).abs() < 2.5, "{folder}: {width}");
    }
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

/// Three folders with the panel on the middle one, reached from an image in the
/// first.
async fn on_iceland(trips: &Trips) -> TestApp {
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    keys(
        &mut app,
        &[Key::GoUp, Key::Down, Key::Down, Key::LookInside],
    )
    .await;
    assert_eq!(panel(&app).dir, trips.path("iceland"));
    app
}

#[tokio::test]
async fn the_listed_folder_opens_from_any_row() {
    let trips = Trips::new();
    for row in 0..2 {
        let mut app = on_iceland(&trips).await;
        keys(&mut app, &vec![Key::Down; row]).await;
        assert_eq!(panel(&app).selected, row.checked_sub(1));
        keys(&mut app, &[Key::OpenListed]).await;
        assert_eq!(current(&app), trips.path("iceland/1.png"));
        assert!(!app.window.folder_panel.is_open());
    }
}

#[tokio::test]
async fn opening_the_folder_around_an_archive_leads_back_to_its_image() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::Down, Key::Open]).await;
    assert!(!app.viewer().unwrap().is_fs());
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::OpenListed]).await;
    assert_eq!(current(&app), trips.path("iceland/2.png"));
}

#[tokio::test]
async fn enter_opens_the_listed_folder_while_nothing_is_selected() {
    let trips = Trips::new();
    // One has archives to list, the other nothing at all.
    for (from, to) in [("alps", "iceland"), ("iceland", "alps")] {
        let mut app = trips.viewing(&format!("{from}/1.png"));
        send(&mut app, Message::Show).await;
        keys(&mut app, &[Key::GoUp]).await;
        let rows = &panel(&app).rows;
        let row = rows
            .iter()
            .position(|&row| panel(&app).path(row) == Some(trips.path(to)));
        send(&mut app, Message::LookInside(row.unwrap())).await;
        assert_eq!(panel(&app).dir, trips.path(to));
        assert_eq!(panel(&app).selected, None);
        keys(&mut app, &[Key::Open]).await;
        assert_eq!(current(&app), trips.path(&format!("{to}/1.png")));
    }
}

#[tokio::test]
async fn enter_waits_until_the_folder_has_been_read() {
    let mut app = enabled(viewing_app(&["/shown/a.png"], 0));
    let dir = absolute(Path::new("/pics")).unwrap();
    // Open stays enabled during the read, but there may be an entry to select.
    put(&mut app, &dir, Some(one_folder(true)));
    for message in [Message::LookInside(0), Message::Key(Key::Open)] {
        let _ = update(&mut app.window, &mut app.shared, message);
    }
    assert_eq!(app.window.opening_since, None);
    assert!(app.window.folder_panel.is_open());
}

#[tokio::test]
async fn an_entered_folder_starts_at_the_top() {
    let mut app = enabled(viewing_app(&["/pics/a.png"], 0));
    let names: Vec<String> = (0..100).map(|row| format!("row {row}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = absolute(Path::new("/pics")).unwrap();
    put(&mut app, &dir, Some(Ok(contents(&names))));
    let mut send = |message| {
        let _ = update(&mut app.window, &mut app.shared, message);
        panel(&app).scroll
    };
    send(Message::Scrolled(1500.0));
    assert_eq!(send(Message::LookInside(45)), 0.0);
    let inside = dir.join("row 45");
    assert_eq!(send(Message::Listed(inside, Ok(contents(&names)))), 0.0);
}

#[tokio::test]
async fn a_page_is_as_long_as_the_visible_list() {
    let mut app = enabled(viewing_app(&["/pics/a.png"], 0));
    let names: Vec<String> = (0..100).map(|row| format!("row {row}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = absolute(Path::new("/pics")).unwrap();
    put(&mut app, &dir, Some(Ok(contents(&names))));
    let visible = view::list_height(&app.window, &app.shared);
    let rows = (0..100).find(|&rows| rows_height(rows + 1) > visible);
    keys(&mut app, &[Key::Down, Key::PageDown]).await;
    assert_eq!(panel(&app).selected, rows);
    assert_eq!(panel(&app).scroll, ROW_STEP);
    keys(&mut app, &[Key::PageUp]).await;
    assert_eq!(panel(&app).selected, Some(0));
}

#[tokio::test]
async fn enter_does_nothing_when_the_filter_leaves_no_matches() {
    let trips = Trips::new();
    let mut app = on_iceland(&trips).await;
    send(&mut app, Message::Filter("nothing".into())).await;
    keys(&mut app, &[Key::Open]).await;
    assert_eq!(panel(&app).dir, trips.path("iceland"));
    assert_eq!(app.window.opening_since, None);
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

/// Put the panel on `dir`, with this `result` of reading it if there is one.
fn put(app: &mut TestApp, dir: &Path, result: Option<Result<Arc<Contents>, String>>) {
    let (mut panel, _) = Panel::open(dir.to_path_buf(), None, false);
    if let Some(result) = result {
        panel.listed(dir, result);
    }
    app.window.folder_panel.open = Some(Box::new(panel));
}

#[tokio::test]
async fn what_cannot_be_opened_has_a_disabled_button_and_no_keys() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    let [alps, empty] = ["alps", "empty"].map(|folder| trips.path(folder));
    let never = "This can't be opened";
    let already = "This folder is already open";
    for (dir, result, reason) in [
        (empty, Some(Ok(false)), "No images or videos in this folder"),
        (alps.clone(), Some(Ok(true)), already),
        (alps, None, already),
        (places::drives(), Some(Ok(false)), never),
        (places::drives(), None, never),
        (r"\\nas".into(), Some(Ok(false)), never),
        (trips.path("iceland"), Some(Err("denied".to_owned())), never),
    ] {
        let contents = |has_media| {
            Arc::new(Contents {
                entries: Vec::new(),
                has_media,
            })
        };
        put(&mut app, &dir, result.map(|result| result.map(contents)));
        let shown = open_container(app.viewer().unwrap());
        let openable = panel(&app).openable(shown.as_ref());
        assert_eq!(openable, Err(reason.to_owned()), "{dir:?}");

        let mut ui = simulator(view(&app.window, &app.shared));
        ui.click("Open").unwrap();
        let sent: Vec<_> = ui.into_messages().collect();
        assert!(sent.is_empty(), "{dir:?}: {sent:?}");

        keys(&mut app, &[Key::OpenListed, Key::Open]).await;
        assert_eq!(panel(&app).dir, dir, "still open");
        assert_eq!(app.window.opening_since, None, "{dir:?}");
        assert!(app.window.toasts.is_empty(), "{dir:?}");
    }
}

/// Whether Open can be clicked, and the reason in its tooltip if it can't.
fn open_button(app: &TestApp) -> (bool, Option<String>) {
    let mut ui = simulator(view(&app.window, &app.shared));
    ui.click("Open").unwrap();
    let can_click = ui.into_messages().count() > 0;
    let shown = open_container(app.viewer().unwrap());
    let reason = panel(app).openable(shown.as_ref()).err();
    assert_eq!(can_click, reason.is_none());
    (can_click, reason)
}

/// One folder called "a", in a folder with or without images.
fn one_folder(has_media: bool) -> Result<Arc<Contents>, String> {
    let entries = vec![Entry::new("a".into(), false)];
    Ok(Arc::new(Contents { entries, has_media }))
}

#[tokio::test]
async fn the_open_button_changes_at_most_once_on_the_way_into_a_folder() {
    let mut app = enabled(viewing_app(&["/shown/a.png"], 0));
    let dir = absolute(Path::new("/pics")).unwrap();
    for (before, after) in [(false, false), (true, true), (false, true), (true, false)] {
        put(&mut app, &dir, Some(one_folder(before)));
        let mut seen = vec![open_button(&app).0];
        for message in [
            Message::LookInside(0),
            Message::Filter("a".into()),
            Message::Listed(dir.join("a"), one_folder(after)),
        ] {
            let _ = update(&mut app.window, &mut app.shared, message);
            seen.push(open_button(&app).0);
        }
        assert_eq!(seen, [before, before, before, after]);
    }
}

#[tokio::test]
async fn during_a_read_the_key_does_what_the_button_shows() {
    let dir = absolute(Path::new("/pics")).unwrap();
    for can_open in [false, true] {
        let mut app = enabled(viewing_app(&["/shown/a.png"], 0));
        put(&mut app, &dir, Some(one_folder(can_open)));
        for message in [Message::LookInside(0), Message::Key(Key::OpenListed)] {
            let _ = update(&mut app.window, &mut app.shared, message);
        }
        assert_eq!(app.window.opening_since.is_some(), can_open);
    }
}

#[tokio::test]
async fn a_disabled_button_gives_no_reason_of_another_folder() {
    let mut app = enabled(viewing_app(&["/pics/a/1.png"], 0));
    let dir = absolute(Path::new("/pics")).unwrap();
    let disabled = |reason: &str| (false, Some(reason.to_owned()));
    let loading = disabled("This folder is still loading");
    put(&mut app, &dir, Some(one_folder(true)));
    assert_eq!(open_button(&app), (true, None));

    let mut after = |message| {
        let _ = update(&mut app.window, &mut app.shared, message);
        open_button(&app)
    };
    // The open folder is known without reading it.
    let already = disabled("This folder is already open");
    assert_eq!(after(Message::LookInside(0)), already);
    let inside = dir.join("a");
    assert_eq!(
        after(Message::Listed(inside.clone(), one_folder(true))),
        already
    );
    assert_eq!(after(Message::LookInside(0)), loading);
    let empty = disabled("No images or videos in this folder");
    let inside = inside.join("a");
    assert_eq!(after(Message::Listed(inside, one_folder(false))), empty);
    assert_eq!(after(Message::LookInside(0)), loading);
}

#[tokio::test]
async fn the_folder_around_an_archive_can_be_opened_once_it_has_been_read() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    app.viewer_mut().unwrap().source = trips.archive("iceland/drone.zip");
    let _ = update(&mut app.window, &mut app.shared, Message::Show);
    assert!(!open_button(&app).0);
    let listed = Message::Listed(trips.path("iceland"), one_folder(true));
    let _ = update(&mut app.window, &mut app.shared, listed);
    assert!(open_button(&app).0);
}

#[tokio::test]
async fn the_open_button_opens_the_listed_folder() {
    let (app, id) = shown(&["alps"]);
    let mut ui = simulator(view(&app.windows[&id], &app.shared));
    ui.click("Open").unwrap();
    let sent: Vec<_> = ui.into_messages().collect();
    let opens = matches!(
        sent[..],
        [AppMessage::FolderPanel(Message::Key(Key::OpenListed))]
    );
    assert!(opens, "{sent:?}");
}

#[tokio::test]
async fn the_count_shows_only_while_filtering() {
    let names: Vec<String> = (0..40).map(|row| format!("row {row}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut app, id) = shown(&names);
    let found = |app: &App, text: &str| {
        let mut ui = simulator(app_view(app, id));
        ui.find(text).is_ok()
    };
    assert!(!found(&app, "40") && !found(&app, "40 of 40"));
    open_panel(&mut app, id).set_filter("row 1".into());
    assert!(found(&app, "13 of 40"));
}

#[test]
fn the_path_makes_room_for_the_count_and_the_button() {
    use crate::i18n::{LANGUAGES, set};

    let long = "a very long name ".repeat(12);
    let dir = absolute(Path::new("/pictures")).unwrap().join(long.trim());
    for language in LANGUAGES {
        set(crate::config::LanguageChoice::Fixed(language));
        let (mut app, id) = reading(&dir);
        open_panel(&mut app, id).set_filter("x".into());
        let mut ui = simulator(view(&app.windows[&id], &app.shared));
        let ellipsis = ui.find("…").unwrap().bounds();
        let label = fl!("folder-panel-open");
        let open = ui.find(label.as_str()).unwrap().bounds();
        // The name is cut to fit, and the box around it is all that is found.
        let name = ui.find(|candidate: Candidate<'_>| match candidate {
            Candidate::Container { bounds, .. }
                if bounds.x > ellipsis.x && bounds.x + bounds.width < open.x =>
            {
                Some(bounds.width - 12.0)
            }
            _ => None,
        });
        let name = name.unwrap();
        // A squeezed text would be narrower than what it says.
        let cut = CutName::new(long.trim().to_owned(), 13.0, name + 0.01);
        assert!((cut.width() - name).abs() < 0.1, "{}: {name}", language.tag);
        let full = crate::ui::text_width(&label, 13.0);
        assert!(open.width > full - 2.5, "{}: {open:?}", language.tag);
    }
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
    let (app, id) = reading(Path::new(r"\\TrueNAS\art"));
    let sent = click_at(&app, id, icon(&app, id, HDD, "Open").center());
    let [Message::GoUpTo(drives)] = &sent[..] else {
        panic!("{sent:?}");
    };
    assert!(places::is_drives(drives));
}

/// What a read of `names` gives, in a folder with images.
fn contents(names: &[&str]) -> Arc<Contents> {
    let entry = |name: &&str| Entry::new(name.into(), name.ends_with(".zip"));
    Arc::new(Contents {
        entries: names.iter().map(entry).collect(),
        has_media: true,
    })
}

#[cfg(windows)]
#[tokio::test]
async fn a_drive_and_a_server_are_looked_into_instead_of_opened() {
    let mut app = enabled(viewing_app(&["/pics/a.png"], 0));
    for (row, name) in ["Q:\\", r"\\nas"].into_iter().enumerate() {
        for message in [
            Message::OpenRow(row),
            Message::Key(Key::Open),
            Message::Key(Key::LookInside),
        ] {
            let listed = contents(&["Q:\\", r"\\nas"]);
            put(&mut app, &places::drives(), Some(Ok(listed)));
            app.window.folder_panel.open.as_mut().unwrap().selected = Some(row);
            let _ = update(&mut app.window, &mut app.shared, message);
            assert_eq!(panel(&app).dir, Path::new(name));
            assert_eq!(app.window.opening_since, None);
        }
    }
}

#[cfg(windows)]
#[tokio::test]
async fn only_rows_in_the_drive_list_have_no_arrow() {
    let (mut app, id) = shown(&[]);
    let names = |dir: &str| match dir {
        "" => ["Q:\\", r"\\nas"],
        _ => ["art", "music"],
    };
    let mut arrow_x = 0.0;
    for (dir, has_arrow) in [(r"\\nas", true), (r"Q:\pics", true), ("", false)] {
        let (mut panel, _) = Panel::open(dir.into(), None, false);
        panel.listed(Path::new(dir), Ok(contents(&names(dir))));
        let win = app.windows.get_mut(&id).unwrap();
        win.folder_panel.open = Some(Box::new(panel));
        if has_arrow {
            arrow_x = icon(&app, id, ARROW, "art").center_x();
        }
        for (row, name) in names(dir).into_iter().enumerate() {
            let name = place(&app, id, &display_name(Path::new(name))).center();
            let end = click_at(&app, id, Point::new(arrow_x, name.y));
            let middle = click_at(&app, id, name);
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
        names.push(name.full().to_owned());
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
    let (parents, name) = view::crumbs(&dir, 70.0);
    assert!(parents.is_empty() && name.is_cut(), "{name:?}");
}

#[test]
fn a_root_has_a_short_name_and_nothing_above_it() {
    let (path, name) = if cfg!(windows) {
        ("C:\\", "C:")
    } else {
        ("/", "/")
    };
    let (parents, crumb) = view::crumbs(Path::new(path), 300.0);
    assert!(parents.is_empty() && !crumb.is_cut());
    assert_eq!(crumb.full(), name);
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
        let button = toolbar_button(&app.window, &app.shared);
        button.is_some_and(|button| simulator(button).find(name).is_ok())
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

#[tokio::test]
async fn a_newer_choice_wins_over_the_way_back_to_an_image() {
    let trips = Trips::new();
    let mut app = trips.viewing("iceland/2.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::Down, Key::Open]).await;
    send(&mut app, Message::Show).await;
    let back = update(
        &mut app.window,
        &mut app.shared,
        Message::Key(Key::OpenListed),
    );
    keys(&mut app, &[Key::GoUp, Key::Up, Key::Up]).await;
    assert_eq!(selected(&app), trips.path("alps"));
    let newer = update(&mut app.window, &mut app.shared, Message::Key(Key::Open));
    settle(&mut app, back).await;
    settle(&mut app, newer).await;
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

#[tokio::test]
async fn choosing_what_is_already_open_stops_an_open_in_progress() {
    let trips = Trips::new();
    let mut app = trips.viewing("alps/1.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::Down, Key::Down]).await;
    let other = update(&mut app.window, &mut app.shared, Message::Key(Key::Open));
    keys(&mut app, &[Key::Up, Key::Up]).await;
    assert_eq!(selected(&app), trips.path("alps"));
    keys(&mut app, &[Key::Open]).await;
    settle(&mut app, other).await;
    assert_eq!(current(&app), trips.path("alps/1.png"));
}

#[tokio::test]
async fn the_way_up_from_what_is_open_is_listed_even_if_hidden() {
    let trips = Trips::new();
    std::fs::create_dir_all(trips.path(".secret/inner")).unwrap();
    std::fs::write(trips.path(".secret/inner/1.png"), []).unwrap();
    std::fs::copy(
        trips.path("iceland/drone.zip"),
        trips.path("alps/.drone.zip"),
    )
    .unwrap();
    hide(&trips.path(".secret"));
    hide(&trips.path("alps/.drone.zip"));

    let mut app = trips.viewing(".secret/inner/1.png");
    send(&mut app, Message::Show).await;
    keys(&mut app, &[Key::GoUp, Key::GoUp]).await;
    assert_eq!(selected(&app), trips.path(".secret"));
    // Also when it is listed again on the way back from somewhere else.
    keys(&mut app, &[Key::Up, Key::Up, Key::LookInside]).await;
    let above = trips.path("alps").parent().unwrap().to_owned();
    send(&mut app, Message::GoUpTo(above)).await;
    let rows = 0..panel(&app).rows.len();
    let mut rows = rows.map(|row| panel(&app).path(row).unwrap());
    assert!(rows.any(|path| path == trips.path(".secret")));

    let mut app = trips.viewing("alps/1.png");
    app.viewer_mut().unwrap().source = trips.archive("alps/.drone.zip");
    send(&mut app, Message::Show).await;
    assert_eq!(selected(&app), trips.path("alps/.drone.zip"));
}

/// Hide a file or folder whose name starts with a dot.
fn hide(path: &Path) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
        let path = windows::core::HSTRING::from(path);
        // SAFETY: the path is terminated and lives through the call.
        let hidden = unsafe { SetFileAttributesW(path.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
        assert_ne!(hidden, 0, "{}", std::io::Error::last_os_error());
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[tokio::test]
async fn tooltips_of_the_path_do_not_cover_it() {
    let (app, id) = reading(&absolute(Path::new("/pics")).unwrap());
    let mut targets = vec![place(&app, id, "Open")];
    if cfg!(windows) {
        targets.push(icon(&app, id, HDD, "Open"));
    }
    for target in targets {
        let at = target.center();
        let tip = tip_at(app_view(&app, id), app.windows[&id].window_size, at).unwrap();
        assert!(tip.y + tip.height < target.y, "{tip:?} over {target:?}");
    }
}

#[cfg(feature = "favorites")]
mod over_favorites {
    use super::*;
    use crate::components::favorites;

    /// The favorites list at the second image of a folder, with an image of
    /// another folder in it, too.
    async fn browsing(trips: &Trips) -> TestApp {
        let mut app = trips.viewing("alps/1.png");
        app.shared.config.advanced.favorites.enabled = true;
        for image in ["alps/1.png", "iceland/2.png"] {
            app.window.session = trips.viewing(image).window.session;
            let star = favorites::Message::Toggle;
            let _ = favorites::update(&mut app.window, &mut app.shared, star);
        }
        let list = favorites::Message::ToggleList;
        let task = favorites::update(&mut app.window, &mut app.shared, list);
        settle(&mut app, task).await;
        assert!(favorites::is_open(&app.window));
        assert_eq!(app.viewer().unwrap().nav.files().len(), 2);
        app
    }

    #[tokio::test]
    async fn the_folder_of_an_image_opens_at_that_image() {
        let trips = Trips::new();
        for (up, open) in [
            (&[][..], Key::OpenListed),
            (&[][..], Key::Open),
            (&[Key::GoUp][..], Key::Open),
        ] {
            let mut app = browsing(&trips).await;
            send(&mut app, Message::Show).await;
            assert_eq!(panel(&app).dir, trips.path("iceland"));
            keys(&mut app, up).await;
            keys(&mut app, &[open]).await;
            assert!(!favorites::is_open(&app.window), "{up:?} {open:?}");
            assert_eq!(current(&app), trips.path("iceland/2.png"));
        }
    }

    #[tokio::test]
    async fn no_folder_is_marked_as_open() {
        let trips = Trips::new();
        let mut app = browsing(&trips).await;
        send(&mut app, Message::Show).await;
        keys(&mut app, &[Key::GoUp]).await;
        let mut ui = simulator(view(&app.window, &app.shared));
        assert!(ui.find("iceland").is_ok() && ui.find("open now").is_err());
    }

    #[tokio::test]
    async fn the_toolbar_button_says_favorites() {
        let trips = Trips::new();
        let mut app = browsing(&trips).await;
        let finds = |app: &TestApp, text: &str| {
            let bar = crate::components::toolbar::view(&app.window, &app.shared);
            simulator(bar).find(text).is_ok()
        };
        assert!(finds(&app, "Favorites") && !finds(&app, "iceland"));
        app.window.session = trips.viewing("iceland/2.png").window.session;
        assert!(finds(&app, "iceland") && !finds(&app, "Favorites"));
    }

    #[tokio::test]
    async fn the_favorites_and_folder_buttons_share_the_toolbar() {
        const BOOKMARK: &str = "\u{F199}";
        let long = "a very long name ".repeat(12);
        for folder in ["pics", long.trim()] {
            let mut app = enabled(viewing_app(&[&format!("/{folder}/a.png")], 0));
            app.shared.config.advanced.favorites.enabled = true;
            app.shared.config.standard.chrome.favorites_button = true;
            for width in [480.0, 600.0, 1024.0] {
                let ui = || {
                    let bar = crate::components::toolbar::view(&app.window, &app.shared);
                    Simulator::with_size(Default::default(), (width, 100.0), bar)
                };
                let [layout, bookmark, chevron] =
                    ["Layout", BOOKMARK, CHEVRON].map(|text| ui().find(text).unwrap().bounds());
                assert!(layout.x + layout.width <= chevron.x, "{width}");
                assert!(chevron.x + chevron.width < bookmark.x, "{width}");
                assert!(
                    bookmark.x + bookmark.width <= width,
                    "{width}: {bookmark:?}"
                );

                let click = |text| {
                    let mut ui = ui();
                    ui.click(text).unwrap();
                    ui.into_messages().collect::<Vec<_>>()
                };
                assert!(matches!(
                    click(BOOKMARK)[..],
                    [AppMessage::Favorites(favorites::Message::ToggleList)]
                ));
                assert!(matches!(
                    click(CHEVRON)[..],
                    [AppMessage::FolderPanel(Message::Toggle)]
                ));
            }
        }
    }
}
