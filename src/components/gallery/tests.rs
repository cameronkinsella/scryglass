use std::path::Path;

use super::*;
use crate::app::state::Session;
use crate::app::target::{Origin, Target};
use crate::app::test_support::{
    TestApp, archive_source, cache_thumb, changed, clipboard_texts, draw_at, finish, into_app,
    settled, viewing_app, write_png,
};
use crate::app::{
    App, ContextMenuMessage, Envelope, Modal, ModalMessage, OpenMessage, ToolbarMessage,
    ViewerMessage,
};
use crate::ui::image_surface::test_keepalive;
use crate::ui::spinner::SPINNER_DELAY;
use widget::Badge;

fn send(app: &mut TestApp, message: impl Into<AppMessage>) {
    let _ = start(app, message);
}

/// Send `message` and return the work it starts.
fn start(app: &mut TestApp, message: impl Into<AppMessage>) -> Task<Envelope> {
    let mut whole = lift(app);
    let id = *whole.windows.keys().next().unwrap();
    let task = crate::app::update(&mut whole, Envelope::Win(id, message.into()));
    lower(app, whole);
    task
}

/// The app's own update takes a whole app, so lend it this one.
fn lift(app: &mut TestApp) -> App {
    let spare = crate::app::test_support::empty_app();
    into_app(std::mem::replace(app, spare)).0
}

fn lower(app: &mut TestApp, mut whole: App) {
    let id = *whole.windows.keys().next().unwrap();
    app.window = whole.windows.remove(&id).unwrap();
    app.shared = whole.shared;
}

fn gallery(app: &mut TestApp) -> &mut Gallery {
    app.viewer_mut().unwrap().gallery.as_deref_mut().unwrap()
}

fn sized(index: usize) -> (usize, Facts) {
    let size = Some((3000, 2000));
    let facts = Facts {
        size,
        ..Facts::default()
    };
    (index, facts)
}

/// A gallery showing all of `names`.
fn showing(names: &[&str], cursor: usize) -> TestApp {
    let mut app = viewing_app(names, cursor);
    send(&mut app, Message::Toggle);
    let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
    let batch = (0..names.len()).map(sized).collect();
    send(&mut app, Message::SizesRead { id, reading, batch });
    view_all(&mut app);
    app
}

fn view_all(app: &mut TestApp) {
    let count = gallery(app).files.len();
    let size = (300, 200);
    let tiles = (0..count).map(|index| Visible { index, size }).collect();
    look_at(app, tiles);
}

/// Report `tiles` as what is in view.
fn look_at(app: &mut TestApp, tiles: Vec<Visible>) {
    let message = Message::Viewed {
        list: gallery(app).list(),
        tiles,
        scale: 1.0,
    };
    send(app, message);
}

fn click(app: &mut TestApp, index: usize) {
    let list = gallery(app).list();
    send(app, Message::Open { list, index });
}

/// Open the menu on a photo.
fn right_click(app: &mut TestApp, index: usize) {
    let list = gallery(app).list();
    send(app, Message::Menu { list, index });
}

/// The file `task` opens in a new window.
async fn beside(task: Task<Envelope>) -> Vec<PathBuf> {
    let opened = finish(task).await.into_iter();
    opened
        .filter_map(|envelope| match envelope {
            Envelope::Win(_, AppMessage::Open(OpenMessage::NewWindow(target))) => Some(target.path),
            _ => None,
        })
        .collect()
}

fn rest(app: &mut TestApp, index: Option<usize>) {
    let list = gallery(app).list();
    send(app, Message::Rested { list, index });
}

fn picture(quality: Quality, height: u32) -> Picture {
    let width = height * 3 / 2;
    Picture {
        handle: Handle::from_rgba(width, height, vec![0; (width * height * 4) as usize]),
        size: (width, height),
        original: (3000, 2000),
        quality,
        kind: Kind::Still,
    }
}

async fn slot(app: &TestApp) -> Arc<OwnedSemaphorePermit> {
    let lane = app.shared.pipeline.thumb_lane();
    Arc::new(lane.acquire_owned().await.unwrap())
}

fn made(app: &mut TestApp, path: &str, result: Result<Option<Picture>, ()>) {
    let id = gallery(app).id;
    let path = PathBuf::from(path);
    let index = gallery(app).place(&path, 0).unwrap();
    let making = Some(app.shared.gallery.start_making(path.clone()));
    send(
        app,
        Message::Made {
            id,
            index,
            path,
            result,
            making,
        },
    );
}

#[test]
fn it_opens_once_the_sizes_in_view_are_known_and_closes_again() {
    let mut app = viewing_app(&["a.png", "b.png"], 1);
    assert!(app.viewer().unwrap().gallery.is_none());
    app.window.context_menu_pos = Some(iced::Point::ORIGIN);
    send(&mut app, Message::Toggle);
    assert!(app.window.gallery_open() && !gallery(&mut app).shown);
    assert!(app.window.context_menu_pos.is_none());
    let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
    for (batch, shown) in [(vec![sized(1)], false), (vec![sized(0)], true)] {
        send(&mut app, Message::SizesRead { id, reading, batch });
        assert_eq!(gallery(&mut app).shown, shown);
    }
    send(&mut app, Message::Toggle);
    assert!(!app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().nav.cursor(), 1);
    // Everything is known by now, so it's there at once.
    send(&mut app, Message::Toggle);
    assert!(gallery(&mut app).shown);
}

#[test]
fn it_spins_while_the_first_sizes_are_read() {
    use iced::window::RedrawRequest;
    let mut app = viewing_app(&["a.png"], 0);
    send(&mut app, Message::Toggle);
    let since = gallery(&mut app).opened_at;
    let next = |app: &TestApp| draw_at(view(&app.window, &app.shared).unwrap(), since).0;
    let appears = RedrawRequest::At(since + SPINNER_DELAY);
    assert_eq!(next(&app), appears);
    gallery(&mut app).shown = true;
    gallery(&mut app).loading = false;
    assert_eq!(next(&app), RedrawRequest::Wait);
}

#[test]
fn sizes_that_never_come_do_not_keep_it_waiting() {
    let mut app = viewing_app(&["a.png"], 0);
    send(&mut app, Message::Toggle);
    let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
    send(&mut app, Message::SizesDone { id, reading });
    assert!(gallery(&mut app).shown);
}

#[test]
fn it_needs_an_image_and_the_setting() {
    let mut app = crate::app::test_support::empty_app();
    send(&mut app, Message::Toggle);
    assert!(!app.window.gallery_open());

    let mut app = viewing_app(&["a.png"], 0);
    app.shared.config.advanced.gallery.enabled = false;
    send(&mut app, Message::Toggle);
    assert!(!app.window.gallery_open());
}

#[test]
fn a_click_shows_that_image() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    click(&mut app, 2);
    assert!(!app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().nav.cursor(), 2);
}

#[test]
fn a_click_lands_through_the_whole_page() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 1);
    let opened = |app: &TestApp| {
        let mut ui = iced_test::simulator(view(&app.window, &app.shared).unwrap());
        ui.point_at(iced::Point::new(20.0, 20.0));
        let redraw = iced::window::Event::RedrawRequested(Instant::now());
        let _ = ui.simulate([iced::Event::Window(redraw)]);
        let _ = ui.simulate(iced_test::simulator::click());
        ui.into_messages().find_map(|message| match message {
            AppMessage::Gallery(Message::Open { index, .. }) => Some(index),
            _ => None,
        })
    };
    assert_eq!(opened(&app), Some(0));
    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    assert_eq!(opened(&app), None, "it only closes the menu");
}

#[test]
fn a_click_on_the_current_image_only_closes() {
    let mut app = showing(&["a.png", "b.png"], 1);
    app.viewer_mut().unwrap().zoom = 3.0;
    click(&mut app, 1);
    assert!(!app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().zoom, 3.0, "the view is untouched");
}

#[test]
fn a_click_on_the_current_image_gives_up_the_move_on_its_way() {
    let mut app = showing(&["a.png", "b.png"], 0);
    app.viewer_mut().unwrap().pending_nav = Some(1);
    click(&mut app, 0);
    assert!(!app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().pending_nav, None);
}

#[cfg(feature = "video")]
#[test]
fn a_video_behind_it_pauses_until_it_closes() {
    for (opens, resumes) in [(0, true), (1, false)] {
        let mut app = viewing_app(&["a.mp4", "b.png"], 0);
        let mut session = crate::video::VideoSession::open(
            "a.mp4".into(),
            Duration::ZERO,
            1.0,
            false,
            false,
            false,
        );
        session.playing = true;
        app.viewer_mut().unwrap().video.session = Some(session);
        send(&mut app, Message::Toggle);
        let is_playing = |app: &TestApp| {
            let session = &app.viewer().unwrap().video.session;
            session.as_ref().is_some_and(|session| session.playing)
        };
        assert!(!is_playing(&app));
        click(&mut app, opens);
        assert_eq!(is_playing(&app), resumes);
    }
}

#[test]
fn what_was_said_of_an_older_list_is_ignored() {
    // The gallery takes on the new list before the message arrives, or with it.
    for followed in [true, false] {
        let mut app = showing(&["a.gif", "b.png", "c.png"], 1);
        let list = gallery(&mut app).list();
        let before = gallery(&mut app).visible.clone();
        let files = vec![PathBuf::from("b.png")];
        let messages = [
            Message::Viewed {
                list,
                tiles: before,
                scale: 1.0,
            },
            Message::Open { list, index: 2 },
            Message::Open { list, index: 0 },
            Message::OpenInNewWindow { list, index: 0 },
            Message::Menu { list, index: 2 },
            Message::Menu { list, index: 0 },
            Message::Rested {
                list,
                index: Some(2),
            },
        ];
        for message in messages {
            app.viewer_mut().unwrap().nav.replace_files(files.clone());
            if followed {
                let _ = settle(&mut app.window, &mut app.shared);
            }
            send(&mut app, message);
            assert!(app.window.gallery_open() && app.window.menu_file().is_none());
            let gallery = gallery(&mut app);
            assert!(gallery.visible.is_empty() && gallery.hovered.is_none());
            assert_eq!(*gallery.files, files);
        }
    }

    // Another folder's first list counts from the same number.
    let old = gallery(&mut showing(&["a.png", "b.png"], 0)).list();
    let mut app = showing(&["c.png", "d.png"], 0);
    let index = 1;
    send(&mut app, Message::Open { list: old, index });
    assert!(app.window.gallery_open());
}

#[tokio::test]
async fn a_changed_file_is_loaded_again_in_every_window() {
    let animation = Picture {
        kind: Kind::Animation,
        ..picture(Quality::Sharp, 300)
    };
    let mut app = showing(&["a.gif", "b.png"], 0);
    made(&mut app, "a.gif", Ok(Some(animation.clone())));
    made(&mut app, "b.png", Ok(Some(animation.clone())));
    rest(&mut app, Some(0));
    let id = gallery(&mut app).id;
    let started = Some(app.shared.gallery.start_making("a.gif".into()));
    let (mut whole, first) = into_app(app);
    let second = showing(&["b.png", "a.gif"], 0).window;
    let windows = [(first, 0), (second.id, 1)];
    whole.windows.insert(second.id, second);

    let changed = settled(&["a.gif"], false);
    let task = crate::app::update(&mut whole, Envelope::Win(first, changed.into()));
    // Every window still shows the old version.
    let shown = |app: &App| {
        let picture = app.shared.gallery.copies.picture("a.gif".as_ref());
        picture.map(|picture| picture.handle.id())
    };
    let old = Some(animation.handle.id());
    let copies = &whole.shared.gallery.copies;
    assert!(copies.current("a.gif".as_ref()).is_none() && shown(&whole) == old);
    assert!(copies.current("b.png".as_ref()).is_some());
    // Nothing is loaded while a saved copy of the old version may be there.
    let steps = |app: &App, window: iced::window::Id| {
        let viewer = app.windows[&window].viewer().unwrap();
        let gallery = viewer.gallery.as_ref().unwrap();
        let work = gallery.work(&Source::Fs, &app.shared.gallery);
        work.map(|(tile, _)| gallery.files[tile.index].clone())
            .collect::<Vec<_>>()
    };
    assert!(!steps(&whole, first).contains(&"a.gif".into()));

    let actions = iced_runtime::task::into_stream(task).unwrap();
    let mut told = std::pin::pin!(actions.filter_map(async |action| match action {
        iced_runtime::Action::Output(told @ Envelope::Win(_, AppMessage::Gallery(_))) => Some(told),
        _ => None,
    }));
    let told = told.next().await.unwrap();
    let _ = crate::app::update(&mut whole, told);
    for (window, index) in windows {
        let viewer = whole.windows[&window].viewer().unwrap();
        let gallery = viewer.gallery.as_ref().unwrap();
        assert_eq!(gallery.unread(0..2), [index]);
        assert!(gallery.reading.is_some());
        assert_eq!(gallery.badge(index), Some(&Badge::animation()));
        assert!(gallery.playing.is_none());
        assert_eq!(gallery.sizes[index], Some((3000, 2000)), "until it is read");
        assert!(steps(&whole, window).contains(&"a.gif".into()));
    }

    // What was made of the old version comes too late.
    let late = Message::Made {
        id,
        index: 0,
        path: "a.gif".into(),
        result: Ok(Some(Picture {
            handle: Handle::from_rgba(1, 1, vec![0; 4]),
            ..animation.clone()
        })),
        making: started,
    };
    let _ = crate::app::update(&mut whole, Envelope::Win(first, late.into()));
    assert!(shown(&whole) == old);

    let new = Picture {
        handle: Handle::from_rgba(1, 1, vec![1; 4]),
        original: (2000, 3000),
        ..animation
    };
    let making = Some(whole.shared.gallery.start_making("a.gif".into()));
    let new = Message::Made {
        id,
        index: 0,
        path: "a.gif".into(),
        result: Ok(Some(new)),
        making,
    };
    let _ = crate::app::update(&mut whole, Envelope::Win(first, new.into()));
    assert!(shown(&whole) != old);
    for (window, index) in windows {
        let viewer = whole.windows[&window].viewer().unwrap();
        let gallery = viewer.gallery.as_ref().unwrap();
        assert_eq!(gallery.sizes[index], Some((2000, 3000)));
        assert_eq!(gallery.badge(index), Some(&Badge::animation()));
    }
    // The pointer still rests on it.
    let viewer = whole.windows[&first].viewer().unwrap();
    assert!(viewer.gallery.as_ref().unwrap().playing.is_some());
}

#[tokio::test]
async fn lost_events_count_as_a_change_of_all_that_is_loaded() {
    let mut app = showing(&["a.png", "b.png"], 0);
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    send(&mut app, settled(&[], true));
    let copies = &app.shared.gallery.copies;
    assert!(copies.current("b.png".as_ref()).is_none());
    let change = Change {
        paths: Arc::default(),
        lost: true,
        held: Arc::default(),
    };
    send(&mut app, Message::Changed(change));
    assert_eq!(gallery(&mut app).unread(0..2), [0, 1]);
}

#[tokio::test]
async fn an_old_copy_never_stands_in_for_the_new_version() {
    let mut app = showing(&["a.png", "b.png"], 0);
    let key = std::path::Path::new("b.png");
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    assert!(copy_of(&app.shared, key).is_some());
    send(&mut app, changed(&["b.png"]));
    assert!(copy_of(&app.shared, key).is_none());
    // The gallery shows it until the file is written.
    assert!(app.shared.gallery.copies.picture(key).is_some());

    // Neither does an old thumbnail in the gallery.
    cache_thumb(&mut app, "a.png", 30, 20);
    send(&mut app, changed(&["a.png"]));
    view_all(&mut app);
    let a = std::path::Path::new("a.png");
    assert!(app.shared.gallery.copies.picture(a).is_none());
}

/// Write a photo of one `color`. `version` is when, so each one counts as new.
fn paint(path: &Path, size: (u32, u32), color: [u8; 3], version: u64) {
    let photo = image::RgbImage::from_pixel(size.0, size.1, image::Rgb(color));
    photo.save(path).unwrap();
    set_version(path, version);
}

fn set_version(path: &Path, version: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    let written = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000 + version);
    file.set_modified(written).unwrap();
}

const OLD: [u8; 3] = [200, 0, 0];
const NEW: [u8; 3] = [0, 0, 200];
const SIZE: (u32, u32) = (600, 400);

/// A gallery of a real photo, which is `OLD` and `SIZE`, and another one. The
/// image being viewed is the other.
async fn on_disk() -> (tempfile::TempDir, TestApp, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let [photo, other] = ["photo.png", "viewed.png"].map(|name| dir.path().join(name));
    paint(&photo, SIZE, OLD, 0);
    paint(&other, SIZE, OLD, 0);
    let mut app = viewing_app(&[photo.to_str().unwrap(), other.to_str().unwrap()], 1);
    let opening = start(&mut app, Message::Toggle);
    #[cfg(feature = "disk-thumbs")]
    app.shared.gallery.save_at(dir.path().join("saved"));
    run(&mut app, vec![opening], |_| {}).await;
    view_and_run(&mut app, |_| {}).await;
    assert_eq!(seen(&app, &photo), Some(OLD));
    (dir, app, photo)
}

/// Have the gallery do `tasks` and all that follows from them, with a `check`
/// after every step.
async fn run(app: &mut TestApp, mut tasks: Vec<Task<Envelope>>, check: impl Fn(&TestApp)) {
    while !tasks.is_empty() {
        for told in finish(Task::batch(std::mem::take(&mut tasks))).await {
            if let Envelope::Win(_, message @ AppMessage::Gallery(_)) = told {
                tasks.push(start(app, message));
                check(app);
            }
        }
    }
}

/// Bring every photo into view and load them.
async fn view_and_run(app: &mut TestApp, check: impl Fn(&TestApp)) {
    let list = gallery(app).list();
    let tiles = (0..gallery(app).files.len()).map(|index| Visible {
        index,
        size: (300, 200),
    });
    let viewed = Message::Viewed {
        list,
        tiles: tiles.collect(),
        scale: 1.0,
    };
    let task = start(app, viewed);
    run(app, vec![task], check).await;
}

fn color(picture: &Picture) -> [u8; 3] {
    let Handle::Rgba { pixels, .. } = &picture.handle else {
        panic!("pixels");
    };
    [pixels[0], pixels[1], pixels[2]]
}

/// The color of the picture the gallery shows of `path`.
fn seen(app: &TestApp, path: &Path) -> Option<[u8; 3]> {
    app.shared.gallery.copies.picture(path).map(color)
}

/// The files to load a preview or a sharp picture of.
fn to_load(app: &TestApp) -> Vec<&Path> {
    let gallery = app.viewer().unwrap().gallery.as_ref().unwrap();
    let work = gallery.work(&Source::Fs, &app.shared.gallery);
    work.map(|(tile, _)| gallery.files[tile.index].as_path())
        .collect()
}

#[tokio::test]
async fn a_changed_photo_shows_its_old_version_until_the_new_one_is_ready() {
    for (case, expected) in [
        ("same dimensions", Some(NEW)),
        ("other dimensions", Some(NEW)),
        ("unreadable", None),
        ("gone", None),
    ] {
        let (_dir, mut app, photo) = on_disk().await;
        match case {
            "same dimensions" => paint(&photo, SIZE, NEW, 1),
            "other dimensions" => paint(&photo, (400, 600), NEW, 1),
            "unreadable" => {
                std::fs::write(&photo, "no longer a photo").unwrap();
                set_version(&photo, 1);
            }
            _ => std::fs::remove_file(&photo).unwrap(),
        }
        let name = photo.to_str().unwrap();
        let check = |app: &TestApp| {
            let gallery = app.viewer().unwrap().gallery.as_ref().unwrap();
            let is_old = seen(app, &photo) == Some(OLD);
            if case == "same dimensions" {
                assert!(seen(app, &photo).is_some(), "{case}");
            }
            // Nothing is stretched, and it isn't taken for the new version.
            assert!(!is_old || gallery.sizes[0] == Some(SIZE), "{case}");
            assert!(!is_old || copy_of(&app.shared, &photo).is_none(), "{case}");
        };
        send(&mut app, changed(&[name]));
        assert_eq!(seen(&app, &photo), Some(OLD), "{case}");
        let task = start(&mut app, settled(&[name], false));
        assert_eq!(seen(&app, &photo), Some(OLD), "{case}");
        check(&app);
        run(&mut app, vec![task], check).await;

        assert_eq!(seen(&app, &photo), expected, "{case}");
        let is_current = app.shared.gallery.copies.current(&photo).is_some();
        assert_eq!(is_current, expected.is_some(), "{case}");
        // Nothing is left to do, and no spinner says there is.
        assert_eq!(to_load(&app), [&photo; 0], "{case}");
        let shared = &app.shared.gallery;
        let gallery = app.viewer().unwrap().gallery.as_ref().unwrap();
        assert!(!gallery.loading && !gallery.is_loading(0, &Source::Fs, shared));
        // What is saved is the new version, never the old one under its name.
        #[cfg(feature = "disk-thumbs")]
        if let Some(stamp) = crate::media::stamp::Stamp::of(&photo) {
            let (container, name) = cache_key(&Source::Fs, &photo);
            let saved = shared.disk().unwrap().load(&container, &name, stamp);
            assert_eq!(saved.as_ref().map(color), expected, "{case}");
        }
    }
}

#[tokio::test]
async fn an_old_picture_of_another_shape_goes_as_soon_as_that_is_known() {
    let mut app = showing(&["a.png", "b.png"], 0);
    for (size, stays) in [
        (Some((3000, 2000)), true),
        // Not every format says.
        (None, true),
        (Some((2000, 3000)), false),
    ] {
        made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
        for change in changes(start(&mut app, settled(&["a.png"], false))).await {
            send(&mut app, change);
        }
        let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
        let facts = Facts {
            size,
            ..Facts::default()
        };
        let batch = vec![(0, facts)];
        send(&mut app, Message::SizesRead { id, reading, batch });
        let copies = &app.shared.gallery.copies;
        assert_eq!(copies.picture("a.png".as_ref()).is_some(), stays);
        assert!(to_load(&app).contains(&Path::new("a.png")));
    }
}

#[tokio::test]
async fn a_file_is_left_alone_while_it_is_being_written() {
    for quality in [Quality::Preview, Quality::Sharp] {
        let mut app = showing(&["a.png"], 0);
        made(&mut app, "a.png", Ok(Some(picture(quality, 300))));
        let started = app.shared.gallery.start_making("a.png".into());
        send(&mut app, changed(&["a.png"]));
        // What was started before may fail on half a file.
        let id = gallery(&mut app).id;
        let failed = Message::Made {
            id,
            index: 0,
            path: "a.png".into(),
            result: Err(()),
            making: Some(started),
        };
        send(&mut app, failed);
        gallery(&mut app).failed.clear();
        let reading = gallery(&mut app).readings;
        let half = Facts {
            size: Some((1, 1)),
            ..Facts::default()
        };
        let batch = vec![(0, half)];
        send(&mut app, Message::SizesRead { id, reading, batch });
        look_at(&mut app, Vec::new());
        view_all(&mut app);
        assert!(to_load(&app).is_empty(), "{quality:?}");
        let copies = &app.shared.gallery.copies;
        assert!(copies.picture("a.png".as_ref()).is_some(), "{quality:?}");

        for change in changes(start(&mut app, settled(&["a.png"], false))).await {
            send(&mut app, change);
        }
        assert_eq!(to_load(&app), [Path::new("a.png")], "{quality:?}");
        let copies = &app.shared.gallery.copies;
        assert!(copies.picture("a.png".as_ref()).is_some(), "{quality:?}");
    }
}

#[tokio::test]
async fn a_window_that_leaves_before_the_file_is_written_keeps_no_other_from_it() {
    let (_dir, mut app, photo) = on_disk().await;
    let name = photo.to_str().unwrap();
    paint(&photo, SIZE, NEW, 1);
    // Another window still claims the copy, and doesn't hear of the change.
    let claimant = app.shared.gallery.copies.claimant();
    let shown = HashSet::from([photo.clone()]);
    app.shared.gallery.copies.show(shown, &claimant);
    send(&mut app, changed(&[name]));
    assert_eq!(to_load(&app), [&photo; 0]);

    let TestApp { window, shared } = &mut app;
    *window = viewing_app(&[name], 0).window;
    collect(shared);
    let opening = start(&mut app, Message::Toggle);
    run(&mut app, vec![opening], |_| {}).await;
    assert_eq!(seen(&app, &photo), Some(OLD));
    view_and_run(&mut app, |app| assert!(seen(app, &photo).is_some())).await;
    assert_eq!(seen(&app, &photo), Some(NEW));
    assert_eq!(to_load(&app), [&photo; 0]);
}

#[tokio::test]
async fn the_last_of_two_edits_in_a_row_wins() {
    // Whether the first one's picture is ready before the second is written.
    for is_ready in [false, true] {
        let (_dir, mut app, photo) = on_disk().await;
        let name = photo.to_str().unwrap();
        let between = [0, 200, 0];
        paint(&photo, SIZE, between, 1);
        send(&mut app, changed(&[name]));
        let mut tasks = Vec::new();
        for change in changes(start(&mut app, settled(&[name], false))).await {
            tasks.push(start(&mut app, change));
        }
        let result = make::sharp(
            &Subject {
                source: Source::Fs,
                path: photo.clone(),
                loaded: None,
            },
            target(&app.shared.config.advanced.gallery, 1.0, (300, 200), None),
            &app.shared.pipeline.decode_opts(),
            None,
        );
        let first = Message::Made {
            id: gallery(&mut app).id,
            index: 0,
            path: photo.clone(),
            result: result.map(Some).map_err(|_| ()),
            making: Some(app.shared.gallery.start_making(photo.clone())),
        };
        let shown = if is_ready { between } else { OLD };
        if is_ready {
            send(&mut app, first.clone());
        }
        paint(&photo, SIZE, NEW, 2);
        send(&mut app, changed(&[name]));
        assert_eq!(seen(&app, &photo), Some(shown));
        tasks.push(start(&mut app, settled(&[name], false)));
        if !is_ready {
            send(&mut app, first);
        }
        assert_eq!(seen(&app, &photo), Some(shown));
        run(&mut app, tasks, |app| {
            assert!([Some(shown), Some(NEW)].contains(&seen(app, &photo)));
        })
        .await;
        assert_eq!(seen(&app, &photo), Some(NEW));
        assert_eq!(to_load(&app), [&photo; 0]);
    }
}

#[tokio::test]
async fn the_badge_is_that_of_the_picture_until_the_new_version_has_its_own() {
    let still = picture(Quality::Sharp, 300);
    let animation = Picture {
        kind: Kind::Animation,
        ..still.clone()
    };
    for (new, badge) in [
        (Ok(Some(animation.clone())), Some(Badge::animation())),
        (Ok(Some(still)), None),
        (Err(()), None),
    ] {
        let mut app = showing(&["a.gif"], 0);
        made(&mut app, "a.gif", Ok(Some(animation.clone())));
        for change in changes(start(&mut app, settled(&["a.gif"], false))).await {
            send(&mut app, change);
        }
        assert_eq!(gallery(&mut app).badge(0), Some(&Badge::animation()));
        // It could be anything by now.
        rest(&mut app, Some(0));
        assert!(gallery(&mut app).playing.is_none());
        made(&mut app, "a.gif", new);
        assert_eq!(gallery(&mut app).badge(0), badge.as_ref());
        assert_eq!(gallery(&mut app).playing.is_some(), badge.is_some());
    }
}

#[cfg(feature = "video")]
#[tokio::test]
async fn a_changed_video_has_its_new_length_once_that_is_read() {
    let seconds = |seconds| Some(Duration::from_secs(seconds));
    let video = |length| Picture {
        kind: Kind::Video {
            duration: seconds(length),
        },
        ..picture(Quality::Sharp, 300)
    };
    let mut app = showing(&["a.mp4"], 0);
    let change = async |app: &mut TestApp| {
        for change in changes(start(app, settled(&["a.mp4"], false))).await {
            send(app, change);
        }
        (gallery(app).id, gallery(app).readings)
    };
    let _ = change(&mut app).await;
    made(&mut app, "a.mp4", Ok(Some(video(5))));
    assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(seconds(5))));
    let (id, reading) = change(&mut app).await;
    view_all(&mut app);
    assert_eq!(gallery(&mut app).unread(0..1), [0]);
    let facts = Facts {
        size: Some((3000, 2000)),
        duration: seconds(9),
    };
    let batch = vec![(0, facts)];
    send(&mut app, Message::SizesRead { id, reading, batch });
    assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(seconds(9))));
    // The picture may come first.
    let _ = change(&mut app).await;
    view_all(&mut app);
    made(&mut app, "a.mp4", Ok(Some(video(7))));
    assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(seconds(7))));
}

/// What the galleries tell themselves about changed files once `task` is done.
async fn changes(task: Task<Envelope>) -> Vec<AppMessage> {
    let told = finish(task).await.into_iter();
    told.filter_map(|told| match told {
        Envelope::Win(_, told @ AppMessage::Gallery(Message::Changed(_))) => Some(told),
        _ => None,
    })
    .collect()
}

/// A gallery playing the photo under the pointer.
fn playing() -> TestApp {
    playing_among(&["a.gif", "b.png"])
}

/// Playing the first of `names`.
fn playing_among(names: &[&str]) -> TestApp {
    let mut app = showing(names, 1);
    let animation = Picture {
        kind: Kind::Animation,
        ..picture(Quality::Sharp, 300)
    };
    made(&mut app, "a.gif", Ok(Some(animation)));
    rest(&mut app, Some(0));
    assert!(gallery(&mut app).playing.is_some());
    app
}

#[test]
fn nothing_plays_under_a_menu() {
    let mut app = playing();
    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    assert!(gallery(&mut app).playing.is_none());
    rest(&mut app, Some(0));
    assert!(gallery(&mut app).playing.is_none());
    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    rest(&mut app, Some(0));
    assert!(gallery(&mut app).playing.is_some());

    // By the time its file can be deleted or renamed, it has stopped.
    right_click(&mut app, 0);
    assert!(gallery(&mut app).playing.is_none());
    for dialog in [ModalMessage::RequestDelete, ModalMessage::RequestRename] {
        right_click(&mut app, 0);
        send(&mut app, dialog);
        rest(&mut app, Some(0));
        assert!(gallery(&mut app).playing.is_none());
        send(&mut app, ModalMessage::Cancel);
    }
}

#[cfg(feature = "folder-panel")]
#[tokio::test]
async fn what_is_open_on_top_has_the_window_to_itself() {
    use crate::components::folder_panel;
    use iced::keyboard::key::Named;
    use iced::mouse;
    let others = folder();
    let mut names = vec!["a.gif"];
    names.extend(others.iter().map(String::as_str));
    let mut app = playing_among(&names);
    app.shared.config.advanced.folder_panel.enabled = true;
    let reactions = |app: &mut TestApp| {
        let whole = lift(app);
        let id = *whole.windows.keys().next().unwrap();
        let size = whole.windows[&id].window_size;
        let page = crate::app::view(&whole, id);
        let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, page);
        // On a photo, beside where the panel is.
        ui.point_at(iced::Point::new(20.0, 120.0));
        let start = Instant::now();
        let redraw = |times: u32| {
            let at = start + 2 * times * HOVER_DELAY;
            iced::Event::Window(iced::window::Event::RedrawRequested(at))
        };
        let _ = ui.simulate([redraw(0), redraw(1)]);
        let _ = ui.simulate(iced_test::simulator::click());
        let _ = ui.tap_key(Named::ArrowDown);
        let _ = ui.tap_key(Named::Enter);
        let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: -900.0 };
        let wheel = iced::Event::Mouse(mouse::Event::WheelScrolled { delta });
        let _ = ui.simulate([wheel, redraw(2)]);
        let mut reactions = Vec::new();
        for told in ui.into_messages() {
            let Envelope::Win(_, AppMessage::Gallery(message)) = told else {
                continue;
            };
            match message {
                Message::Open { .. } => reactions.push("opens"),
                Message::Rested { index: Some(_), .. } => reactions.push("plays"),
                Message::Viewed { tiles, .. } if tiles.iter().all(|tile| tile.index > 0) => {
                    reactions.push("scrolls");
                }
                _ => {}
            }
        }
        lower(app, whole);
        reactions
    };
    let all = ["plays", "opens", "opens", "scrolls", "plays"];
    assert_eq!(reactions(&mut app), all);
    app.window.help_open = true;
    assert_eq!(reactions(&mut app), [""; 0], "under the help card");
    app.window.help_open = false;
    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    assert_eq!(reactions(&mut app), ["scrolls"], "under a menu");
    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    rest(&mut app, Some(0));
    assert!(gallery(&mut app).playing.is_some());
    send(&mut app, folder_panel::Message::Show);
    assert!(app.window.folder_panel.is_open() && app.window.gallery_open());
    assert!(gallery(&mut app).playing.is_none());
    assert_eq!(reactions(&mut app), [""; 0], "under the folder panel");
}

#[test]
fn escape_closes_what_is_on_top_first() {
    let mut app = showing(&["a.png"], 0);
    let escape = || AppMessage::Viewer(ViewerMessage::Escape);

    app.window.help_open = true;
    send(&mut app, escape());
    assert!(!app.window.help_open && app.window.gallery_open());

    send(&mut app, ToolbarMessage::ToggleLayoutMenu);
    assert!(app.window.open_menu.is_some());
    send(&mut app, escape());
    assert!(app.window.open_menu.is_none() && app.window.gallery_open());

    app.window.fullscreen = true;
    send(&mut app, escape());
    assert!(!app.window.fullscreen && app.window.gallery_open());

    send(&mut app, escape());
    assert!(!app.window.gallery_open());
}

#[test]
fn what_acts_on_the_image_does_nothing() {
    let mut app = showing(&["a.png", "b.png"], 0);
    let before = app.shared.config.clone();
    let zoom = app.viewer().unwrap().zoom;
    for message in [
        AppMessage::Viewer(ViewerMessage::Next),
        ViewerMessage::Last.into(),
        ViewerMessage::ZoomStep(1).into(),
        ViewerMessage::Rotate(1).into(),
        ViewerMessage::ToggleInfo.into(),
        ViewerMessage::DragStart.into(),
        ToolbarMessage::ToggleFilmstrip.into(),
        ToolbarMessage::ToggleSlider.into(),
        ToolbarMessage::ToggleZoomMenu.into(),
        ModalMessage::RequestDelete.into(),
        ModalMessage::RequestRename.into(),
        ContextMenuMessage::Show.into(),
        ContextMenuMessage::CopyImage.into(),
        ContextMenuMessage::CopyFilePath.into(),
        ContextMenuMessage::OpenNewWindow.into(),
    ] {
        send(&mut app, message);
    }
    let viewer = app.viewer().unwrap();
    assert_eq!((viewer.nav.cursor(), viewer.rotation), (0, 0));
    assert_eq!(viewer.zoom, zoom);
    assert!(app.shared.config == before);
    assert!(app.window.modal.is_none() && app.window.open_menu.is_none());
    assert!(app.window.gallery_open());

    send(&mut app, ToolbarMessage::ToggleFooter);
    assert!(app.shared.config != before);
}

#[test]
fn a_right_click_opens_the_menu_on_that_photo() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    app.window.last_cursor_pos = iced::Point::new(500.0, 300.0);
    for (index, name) in [(2, "c.png"), (1, "b.png")] {
        right_click(&mut app, index);
        assert_eq!(
            app.window.context_menu_pos,
            Some(app.window.last_cursor_pos)
        );
        let target = &app.window.menu_file().unwrap().target;
        assert_eq!(target.path, Path::new(name));
        assert_eq!(target.origin, Origin::Thumbnail);
    }
    assert!(app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().nav.cursor(), 0);
}

#[test]
fn hiding_the_toolbar_keeps_the_menu_on_its_photo() {
    let mut app = showing(&["a.png", "b.png"], 0);
    app.window.last_cursor_pos = iced::Point::new(500.0, 300.0);
    right_click(&mut app, 1);
    let place = app.window.context_menu_pos;
    let shown = app.shared.config.standard.chrome.toolbar;
    for shown in [!shown, shown] {
        send(&mut app, ToolbarMessage::ToggleToolbar);
        assert_eq!(app.shared.config.standard.chrome.toolbar, shown);
        assert!(app.window.gallery_open());
        assert!(place.is_some() && app.window.context_menu_pos == place);
        assert_eq!(app.window.marked_thumbnail(), Some(Path::new("b.png")));
    }
}

#[test]
fn the_wheel_closes_a_photos_menu_except_over_the_menu() {
    use iced::mouse;
    let names = folder();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut app = showing(&names, 0);
    app.window.last_cursor_pos = iced::Point::new(200.0, 100.0);
    right_click(&mut app, 1);
    for (at, stays) in [((230.0, 130.0), true), ((20.0, 120.0), false)] {
        let mut whole = lift(&mut app);
        let id = *whole.windows.keys().next().unwrap();
        let size = whole.windows[&id].window_size;
        let page = crate::app::view(&whole, id);
        let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, page);
        ui.point_at(iced::Point::from(at));
        let delta = mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 };
        let wheel = mouse::Event::WheelScrolled { delta };
        let _ = ui.simulate([iced::Event::Mouse(wheel)]);
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = crate::app::update(&mut whole, message);
        }
        lower(&mut app, whole);
        assert_eq!(app.window.context_menu_pos.is_some(), stays, "{at:?}");
    }
    assert!(app.window.gallery_open());
}

#[tokio::test]
async fn a_middle_or_command_click_opens_a_window_and_leaves_the_gallery() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    let list = gallery(&mut app).list();
    let middle = start(&mut app, Message::OpenInNewWindow { list, index: 2 });
    assert_eq!(beside(middle).await, [PathBuf::from("c.png")]);
    app.window.modifiers = iced::keyboard::Modifiers::COMMAND;
    let click = start(&mut app, Message::Open { list, index: 1 });
    assert_eq!(beside(click).await, [PathBuf::from("b.png")]);
    assert!(app.window.gallery_open());
    assert_eq!(app.viewer().unwrap().nav.cursor(), 0);

    // A photo of an older list may be another file by now.
    let files = vec![PathBuf::from("b.png"), PathBuf::from("c.png")];
    app.viewer_mut().unwrap().nav.replace_files(files);
    let late = update(
        &mut app.window,
        &mut app.shared,
        Message::OpenInNewWindow { list, index: 1 },
    );
    assert_eq!(late.units(), 0);
}

/// The menu as it's on screen.
fn menu_shows(app: &mut TestApp, text: &str) -> bool {
    let whole = lift(app);
    let id = *whole.windows.keys().next().unwrap();
    let shows = iced_test::simulator(crate::app::view(&whole, id))
        .find(text)
        .is_ok();
    lower(app, whole);
    shows
}

#[tokio::test]
async fn a_menu_on_a_photo_of_known_size_loads_no_pixels() {
    let dir = tempfile::tempdir().unwrap();
    // The gallery says otherwise, which tells where the header has it from.
    let files = ["a.png", "b.png"].map(|name| write_png(&dir, name, 4, 3));
    let names = files.each_ref().map(|file| file.to_str().unwrap());
    for is_known in [true, false] {
        let mut app = showing(&names, 0);
        app.viewer_mut().unwrap().in_flight_thumbs.clear();
        if !is_known {
            gallery(&mut app).forget(&[files[1].clone()].into(), false);
        }
        let list = gallery(&mut app).list();
        let task = start(&mut app, Message::Menu { list, index: 1 });
        let loads = !app.viewer().unwrap().in_flight_thumbs.is_empty();
        assert_eq!(loads, !is_known);
        assert_eq!(menu_shows(&mut app, "3000 × 2000 pixels  |  …"), is_known);
        for envelope in finish(task).await {
            if let Envelope::Win(_, message @ AppMessage::ContextMenu(_)) = envelope {
                send(&mut app, message);
            }
        }
        let size = crate::ui::format_file_size(std::fs::metadata(&files[1]).unwrap().len());
        let dimensions = if is_known { "3000 × 2000" } else { "4 × 3" };
        let details = format!("{dimensions} pixels  |  {size}");
        assert!(menu_shows(&mut app, &details), "{details}");
    }
}

#[test]
fn a_menu_in_an_archive_loads_nothing_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = viewing_app(&["a.png", "b.png"], 0);
    app.viewer_mut().unwrap().source = archive_source(&dir, &["a.png", "b.png"]);
    send(&mut app, Message::Toggle);
    let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
    let batch = vec![sized(0), sized(1)];
    send(&mut app, Message::SizesRead { id, reading, batch });
    app.viewer_mut().unwrap().in_flight_thumbs.clear();
    let list = gallery(&mut app).list();
    let task = start(&mut app, Message::Menu { list, index: 1 });
    assert_eq!(task.units(), 0);
    assert!(app.viewer().unwrap().in_flight_thumbs.is_empty());
    assert!(menu_shows(&mut app, "Copy image") && menu_shows(&mut app, "b.png"));
    assert!(!menu_shows(&mut app, "Rename") && !menu_shows(&mut app, "Delete"));
}

/// What a shortcut or menu entry did: open a dialog, copy a text or open a window.
/// Never for one that does anything else, which this would really do.
async fn outcome(app: &mut TestApp, task: Task<Envelope>) -> Option<String> {
    match app.window.modal.take() {
        Some(Modal::ConfirmDelete(target)) => return Some(format!("delete {}", target.name())),
        Some(Modal::Rename { target, .. }) => return Some(format!("rename {}", target.name())),
        _ => {}
    }
    if task.units() == 0 {
        return None;
    }
    if !std::mem::take(&mut app.window.toasts).is_empty() {
        return clipboard_texts(task).next().await;
    }
    let opened = beside(task).await;
    Some(format!("open {}", opened.first()?.display()))
}

#[tokio::test]
async fn shortcuts_need_an_open_menu_and_act_on_its_photo() {
    let mut app = showing(&["one/a.png", "one/b.png"], 0);
    for (shortcut, expected) in [
        (
            AppMessage::from(ModalMessage::RequestDelete),
            "delete b.png",
        ),
        (ModalMessage::RequestRename.into(), "rename b.png"),
        (ContextMenuMessage::CopyFilePath.into(), "one/b.png"),
        (ContextMenuMessage::OpenNewWindow.into(), "open one/b.png"),
    ] {
        for (menu, expected) in [
            ("none", None),
            ("open", Some(expected)),
            ("used", None),
            ("dismissed", None),
        ] {
            if ["open", "dismissed"].contains(&menu) {
                right_click(&mut app, 1);
            }
            if menu == "dismissed" {
                send(&mut app, ContextMenuMessage::Dismiss);
            }
            let task = start(&mut app, shortcut.clone());
            let outcome = outcome(&mut app, task).await;
            assert_eq!(outcome.as_deref(), expected, "{shortcut:?}, menu {menu}");
            assert!(app.window.context_menu_pos.is_none() && app.window.gallery_open());
        }
    }

    // Copying would replace the real clipboard, so it's never run. The image
    // behind isn't loaded, which copying that one would complain about.
    let copy = || ContextMenuMessage::CopyImage;
    assert_eq!(start(&mut app, copy()).units(), 0);
    right_click(&mut app, 1);
    assert!(start(&mut app, copy()).units() > 0);
    assert!(app.window.toasts.is_empty() && app.window.context_menu_pos.is_none());
    assert_eq!(start(&mut app, copy()).units(), 0);

    // Everything about the image behind stays off under a menu too.
    for message in [
        AppMessage::Viewer(ViewerMessage::Next),
        ViewerMessage::Rotate(1).into(),
        ContextMenuMessage::Show.into(),
    ] {
        right_click(&mut app, 1);
        send(&mut app, message);
        let viewer = app.viewer().unwrap();
        assert_eq!((viewer.nav.cursor(), viewer.rotation), (0, 0));
        let menu = app.window.menu_file();
        assert!(menu.is_none_or(|file| file.target.path == Path::new("one/b.png")));
    }
}

#[tokio::test]
async fn every_menu_entry_works_on_the_photo() {
    let mut app = showing(&["one/a.png", "one/b.png"], 0);
    // The others would change the real clipboard or open a window of the system.
    for (entry, expected) in [
        ("Copy image", None),
        ("Copy file", None),
        ("Copy file path", Some("one/b.png")),
        ("Copy filename", Some("b.png")),
        ("Open in new window", Some("open one/b.png")),
        ("Open image location", None),
        ("Image properties", None),
        ("Rename", Some("rename b.png")),
        ("Delete", Some("delete b.png")),
    ] {
        right_click(&mut app, 1);
        let whole = lift(&mut app);
        let id = *whole.windows.keys().next().unwrap();
        let size = whole.windows[&id].window_size;
        let page = crate::app::view(&whole, id);
        let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, page);
        ui.click(entry).unwrap();
        let told: Vec<_> = ui.into_messages().collect();
        lower(&mut app, whole);
        let [Envelope::Win(_, message)] = told.as_slice() else {
            panic!("{entry}: {told:?}");
        };
        let target = match message {
            AppMessage::ContextMenu(ContextMenuMessage::Run(_, target))
            | AppMessage::Modal(ModalMessage::Rename(target) | ModalMessage::Delete(target)) => {
                target
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(target.path, Path::new("one/b.png"));
        if expected.is_some() {
            let task = start(&mut app, message.clone());
            let outcome = outcome(&mut app, task).await;
            assert_eq!(outcome.as_deref(), expected, "{entry}");
            assert!(app.window.gallery_open() && app.window.context_menu_pos.is_none());
        }
    }

    // One for the image behind does nothing.
    let behind = Target {
        origin: Origin::Viewer,
        ..Target::thumbnail(Source::Fs, "one/a.png".into())
    };
    send(&mut app, ModalMessage::Delete(behind));
    assert!(app.window.modal.is_none());
}

#[test]
fn the_photo_stays_marked_until_its_menu_and_dialog_are_gone() {
    let mut app = showing(&["b.png", "a.png"], 0);
    let is_marked = |app: &TestApp| app.window.marked_thumbnail() == Some(Path::new("b.png"));
    let drawn = |app: &TestApp| {
        let page = view(&app.window, &app.shared).unwrap();
        draw_at(page, Instant::now()).1
    };
    let plain = drawn(&app);
    right_click(&mut app, 0);
    let marked = drawn(&app);
    assert!(is_marked(&app));
    assert!(marked != plain);
    for dialog in [ModalMessage::RequestDelete, ModalMessage::RequestRename] {
        right_click(&mut app, 0);
        send(&mut app, dialog);
        assert!(app.window.context_menu_pos.is_none() && app.window.modal.is_some());
        assert!(is_marked(&app) && drawn(&app) == marked);
        send(&mut app, ModalMessage::Cancel);
        assert!(!is_marked(&app) && drawn(&app) == plain);
    }
    right_click(&mut app, 0);
    send(&mut app, ContextMenuMessage::Dismiss);
    assert!(drawn(&app) == plain);
}

/// The messages of a click with `button` at `at` in the whole window.
fn click_at(app: &mut TestApp, at: iced::Point, button: iced::mouse::Button) -> Vec<AppMessage> {
    use iced::mouse::Event::{ButtonPressed, ButtonReleased};
    let whole = lift(app);
    let id = *whole.windows.keys().next().unwrap();
    let size = whole.windows[&id].window_size;
    let page = crate::app::view(&whole, id);
    let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, page);
    ui.point_at(at);
    let redraw = iced::window::Event::RedrawRequested(Instant::now());
    let _ = ui.simulate([iced::Event::Window(redraw)]);
    let _ = ui.simulate([ButtonPressed(button), ButtonReleased(button)].map(iced::Event::Mouse));
    let told = ui.into_messages();
    let told = told.filter_map(|envelope| match envelope {
        Envelope::Win(_, AppMessage::Gallery(Message::Viewed { .. })) => None,
        Envelope::Win(_, message) => Some(message),
        _ => None,
    });
    let told = told.collect();
    lower(app, whole);
    told
}

#[test]
fn a_click_beside_an_open_menu_closes_it_and_opens_nothing() {
    use iced::mouse::Button::{Left, Right};
    for fullscreen in [false, true] {
        let mut app = showing(&["a.png", "b.png"], 0);
        app.window.fullscreen = fullscreen;
        // Both photos are in the first row.
        let (first, second) = (
            iced::Point::new(60.0, 120.0),
            iced::Point::new(400.0, 120.0),
        );
        app.window.last_cursor_pos = second;
        let told = click_at(&mut app, second, Right);
        let [AppMessage::Gallery(Message::Menu { index: 1, .. })] = told.as_slice() else {
            panic!("{told:?}");
        };
        send(&mut app, told[0].clone());

        let dismisses = |told: Vec<AppMessage>| {
            let [message] = told.as_slice() else {
                panic!("{told:?}");
            };
            matches!(
                message,
                AppMessage::ContextMenu(ContextMenuMessage::Dismiss)
            )
        };
        assert!(dismisses(click_at(&mut app, first, Left)));
        let empty = iced::Point::new(60.0, 560.0);
        assert!(dismisses(click_at(&mut app, empty, Right)));
        // The menu itself covers what is under it.
        let on_menu = second + iced::Vector::new(20.0, 10.0);
        assert!(click_at(&mut app, on_menu, Right).is_empty());
        // On another photo it moves there.
        let told = click_at(&mut app, first, Right);
        let [AppMessage::Gallery(Message::Menu { index: 0, .. })] = told.as_slice() else {
            panic!("{told:?}");
        };
        app.window.last_cursor_pos = first;
        send(&mut app, told[0].clone());
        assert_eq!(app.window.context_menu_pos, Some(first));
        assert_eq!(app.window.marked_thumbnail(), Some(Path::new("a.png")));

        // It takes the place of a menu of the toolbar.
        if !fullscreen {
            send(&mut app, ToolbarMessage::ToggleLayoutMenu);
            assert!(app.window.open_menu.is_some());
            let told = click_at(&mut app, first, Right);
            assert_eq!(told.len(), 1);
            send(&mut app, told[0].clone());
            assert!(app.window.open_menu.is_none());
            assert_eq!(app.window.marked_thumbnail(), Some(Path::new("a.png")));
        }

        // Under a dialog or the help there is nothing to click.
        send(&mut app, ModalMessage::RequestDelete);
        assert!(app.window.modal.is_some());
        let is_menu = |told: &AppMessage| matches!(told, AppMessage::Gallery(Message::Menu { .. }));
        assert!(!click_at(&mut app, first, Right).iter().any(is_menu));
        send(&mut app, ModalMessage::Cancel);
        app.window.help_open = true;
        assert!(!click_at(&mut app, first, Right).iter().any(is_menu));
    }
}

#[cfg(feature = "folder-panel")]
#[test]
fn a_right_click_beside_the_folder_panel_opens_no_menu() {
    use crate::components::folder_panel;
    let mut app = showing(&["a.png", "b.png"], 0);
    app.shared.config.advanced.folder_panel.enabled = true;
    send(&mut app, folder_panel::Message::Show);
    assert!(app.window.folder_panel.is_open());
    let photo = iced::Point::new(60.0, 120.0);
    let told = click_at(&mut app, photo, iced::mouse::Button::Right);
    let is_menu = |told: &AppMessage| matches!(told, AppMessage::Gallery(Message::Menu { .. }));
    assert!(!told.iter().any(is_menu), "{told:?}");
}

#[test]
fn closing_the_file_closes_it_too() {
    let mut app = showing(&["a.png"], 0);
    send(&mut app, OpenMessage::CloseFile);
    assert!(!app.window.gallery_open());
}

#[tokio::test]
async fn at_most_two_things_load_at_once() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    assert_eq!((gallery(&mut app).slots, gallery(&mut app).jobs), (2, 0));
    let id = gallery(&mut app).id;
    for jobs in 1..=2 {
        let slot = slot(&app).await;
        send(&mut app, Message::Slot { id, slot });
        assert_eq!(gallery(&mut app).jobs, jobs);
        assert_eq!(gallery(&mut app).slots, 2 - jobs);
    }
    assert!(gallery(&mut app).loading);
    // One ends, so there is a turn to ask for.
    made(&mut app, "a.png", Ok(None));
    assert_eq!((gallery(&mut app).slots, gallery(&mut app).jobs), (1, 1));
}

/// Jump to three photos starting at `first`.
fn jump(app: &mut TestApp, first: usize) {
    let size = (300, 200);
    let tiles = (first..first + 3).map(|index| Visible { index, size });
    let tiles = tiles.collect();
    look_at(app, tiles);
}

const JUMPS: usize = 10;

/// A folder with three photos for each of [`JUMPS`] views.
fn folder() -> Vec<String> {
    (0..JUMPS * 3)
        .map(|index| format!("{index:02}.png"))
        .collect()
}

#[tokio::test]
async fn after_many_jumps_every_turn_goes_to_the_view() {
    let names = folder();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut app = showing(&names, 0);
    let id = gallery(&mut app).id;
    let mut running = std::collections::VecDeque::new();
    for view in 0..JUMPS {
        jump(&mut app, view * 3);
        // Nothing can take back the jobs that already run, but there are never
        // more than two, and what follows them is in view.
        if running.len() == SLOTS {
            let left: PathBuf = running.pop_front().unwrap();
            made(&mut app, left.to_str().unwrap(), Ok(None));
        }
        while running.len() < SLOTS {
            let before = gallery(&mut app).previewed.clone();
            let slot = slot(&app).await;
            send(&mut app, Message::Slot { id, slot });
            let gallery = gallery(&mut app);
            let started = gallery.previewed.difference(&before).next().cloned();
            let started = started.expect("the turn went to nothing");
            let index = gallery.place(&started, 0).unwrap();
            assert!((view * 3..view * 3 + 3).contains(&index), "view {view}");
            running.push_back(started);
        }
        assert!(gallery(&mut app).slots + gallery(&mut app).jobs <= SLOTS);
    }
}

#[tokio::test]
async fn a_finished_photo_is_not_started_again_before_its_result_is_in() {
    let mut app = showing(&["a.png"], 0);
    let (id, turn) = (gallery(&mut app).id, slot(&app).await);
    let turn = Message::Slot { id, slot: turn };
    let job = update(&mut app.window, &mut app.shared, turn);
    let mut job = iced_runtime::task::into_stream(job).unwrap();
    let Some(iced_runtime::Action::Output(result)) = job.next().await else {
        panic!("the job had no result");
    };

    let turn = slot(&app).await;
    send(&mut app, Message::Slot { id, slot: turn });
    assert_eq!(gallery(&mut app).jobs, 1);
    send(&mut app, result);
    assert_eq!(gallery(&mut app).jobs, 0);
    assert!(gallery(&mut app).slots > 0, "the sharp copy is next");
}

#[test]
fn loading_ends_when_every_tile_is_sharp_or_failed() {
    let mut app = showing(&["a.png", "b.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    made(&mut app, "b.png", Err(()));
    app.viewer_mut().unwrap().in_flight_thumbs.clear();
    gallery(&mut app).slots = 0;
    let _ = pump(&mut app.window, &mut app.shared);
    let viewer = app.viewer().unwrap();
    assert!(!viewer.gallery.as_ref().unwrap().loading);
    // Now the rest of the folder gets its thumbnails.
    assert!(!viewer.in_flight_thumbs.is_empty());
}

#[test]
fn a_filmstrip_thumbnail_stands_in_at_once() {
    let mut app = viewing_app(&["a.png"], 0);
    cache_thumb(&mut app, "a.png", 30, 20);
    send(&mut app, Message::Toggle);
    view_all(&mut app);
    let copies = &app.shared.gallery.copies;
    let copy = copies.picture(std::path::Path::new("a.png")).unwrap();
    assert_eq!((copy.quality, copy.size), (Quality::Preview, (30, 20)));
    assert_eq!(gallery(&mut app).sizes[0], Some((30, 20)));
}

#[test]
fn photos_coming_into_view_keep_their_copies_past_the_limit() {
    let quality = |app: &TestApp, name: &str| {
        let copy = app
            .shared
            .gallery
            .copies
            .picture(std::path::Path::new(name));
        copy.map(|copy| copy.quality)
    };
    let look_at = |app: &mut TestApp, indices: &[usize]| {
        let size = (300, 200);
        let tiles = indices.iter().map(|&index| Visible { index, size });
        look_at(app, tiles.collect());
    };
    // With no memory to spare, the hidden copy goes and its thumbnail stands in.
    for (is_kept, expected) in [(true, Quality::Sharp), (false, Quality::Preview)] {
        let mut app = showing(&["a.png", "b.png", "c.png"], 0);
        made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
        cache_thumb(&mut app, "a.png", 30, 20);
        cache_thumb(&mut app, "b.png", 30, 20);
        look_at(&mut app, &[2]);
        let copies = &mut app.shared.gallery.copies;
        copies.set_limit(if is_kept { copies.bytes() } else { 0 });
        assert_eq!(quality(&app, "a.png").is_some(), is_kept);
        look_at(&mut app, &[1, 0]);
        assert_eq!(quality(&app, "a.png"), Some(expected));
        assert_eq!(quality(&app, "b.png"), Some(Quality::Preview));
    }
}

#[cfg(feature = "video")]
#[test]
fn a_duration_that_comes_after_the_thumbnail_is_on_the_badge() {
    let mut app = viewing_app(&["a.mp4"], 0);
    send(&mut app, Message::Toggle);
    view_all(&mut app);
    made(&mut app, "a.mp4", Ok(Some(picture(Quality::Preview, 300))));
    assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(None)));
    let (id, reading) = (gallery(&mut app).id, gallery(&mut app).readings);
    let duration = Some(Duration::from_secs(75));
    let facts = Facts {
        duration,
        ..sized(0).1
    };
    send(
        &mut app,
        Message::SizesRead {
            id,
            reading,
            batch: vec![(0, facts)],
        },
    );
    assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(duration)));
}

#[cfg(feature = "video")]
#[test]
fn a_video_shows_its_duration_with_its_picture() {
    let duration = Some(Duration::from_secs(75));
    let video = Picture {
        kind: Kind::Video { duration },
        ..picture(Quality::Sharp, 300)
    };
    for from_another_window in [false, true] {
        let mut app = viewing_app(&["a.mp4"], 0);
        send(&mut app, Message::Toggle);
        view_all(&mut app);
        assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(None)));
        if from_another_window {
            let copies = &mut app.shared.gallery.copies;
            let other = copies.claimant();
            copies.insert("a.mp4".into(), video.clone(), &other);
            view_all(&mut app);
        } else {
            made(&mut app, "a.mp4", Ok(Some(video.clone())));
        }
        assert_eq!(gallery(&mut app).badge(0), Some(&Badge::video(duration)));
        assert_eq!(gallery(&mut app).sizes[0], Some((3000, 2000)));
        // That was all there is to read.
        assert!(gallery(&mut app).unread(0..1).is_empty());
    }
}

#[test]
fn a_file_whose_size_came_from_a_picture_is_still_read_later() {
    let mut app = viewing_app(&["a.png"], 0);
    send(&mut app, Message::Toggle);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    assert_eq!(gallery(&mut app).sizes[0], Some((3000, 2000)));
    send(&mut app, Message::Toggle);
    assert!(gallery(&mut app).reading.is_none());
    send(&mut app, Message::Toggle);
    assert!(gallery(&mut app).reading.is_some());
}

#[test]
fn a_texture_that_comes_late_is_made_again_at_the_new_size() {
    let mut app = showing(&["a.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    let key = PathBuf::from("a.png");
    assert!(gallery(&mut app).fitting.contains(&key));
    let claimant = &app.viewer().unwrap().gallery.as_ref().unwrap().claimant;
    let copies = &app.shared.gallery.copies;
    let fit = copies.fit(&key, claimant, (300, 200)).unwrap();

    let tiles = vec![Visible {
        index: 0,
        size: (360, 240),
    }];
    look_at(&mut app, tiles);
    let fitted = |app: &mut TestApp, fit| Message::Fitted {
        id: gallery(app).id,
        index: 0,
        path: "a.png".into(),
        fit,
        texture: Some(test_keepalive()),
    };
    let message = fitted(&mut app, fit.clone());
    send(&mut app, message);
    assert!(gallery(&mut app).fitting.contains(&key));
    let message = fitted(
        &mut app,
        Fit {
            to: (360, 240),
            ..fit
        },
    );
    send(&mut app, message);
    assert!(!gallery(&mut app).fitting.contains(&key));
}

#[test]
fn closing_frees_textures_at_once_and_the_rest_later() {
    let mut app = showing(&["a.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    send(&mut app, Message::Toggle);
    assert!(app.shared.gallery.copies.bytes() > 0);

    let (id, changes) = (gallery(&mut app).id, gallery(&mut app).changes);
    // Opened again before the time was up.
    send(&mut app, Message::Toggle);
    send(&mut app, Message::Toggle);
    let closed = |changes| Message::Evict {
        id,
        since: Hidden::Closed(changes),
    };
    send(&mut app, closed(changes));
    assert!(app.shared.gallery.copies.bytes() > 0);

    let changes = gallery(&mut app).changes;
    send(&mut app, closed(changes));
    assert_eq!(app.shared.gallery.copies.bytes(), 0);
    // The sizes stay, so it opens at once without reading the files again.
    send(&mut app, Message::Toggle);
    assert!(gallery(&mut app).shown && gallery(&mut app).reading.is_none());
}

#[test]
fn a_minimized_window_frees_its_images_unless_it_returns() {
    let mut app = showing(&["a.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    app.window.minimized = true;
    app.window.decay_generation += 1;
    let _ = on_state_change(&mut app.window, &mut app.shared);
    let generation = app.window.decay_generation;
    let id = gallery(&mut app).id;
    let hidden = |generation| Message::Evict {
        id,
        since: Hidden::Background(generation),
    };
    send(&mut app, hidden(generation - 1));
    assert!(app.shared.gallery.copies.bytes() > 0);
    send(&mut app, hidden(generation));
    assert_eq!(app.shared.gallery.copies.bytes(), 0);
    assert_eq!(gallery(&mut app).slots, 2, "asked for before it was hidden");

    app.window.minimized = false;
    let _ = on_state_change(&mut app.window, &mut app.shared);
    assert!(gallery(&mut app).loading);
}

#[test]
fn an_unfocused_window_keeps_what_is_on_screen() {
    let mut app = showing(&["a.png", "b.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    let one = app.shared.gallery.copies.bytes() / 2;
    let tiles = vec![Visible {
        index: 0,
        size: (300, 200),
    }];
    look_at(&mut app, tiles);
    let generation = app.window.decay_generation;
    let id = gallery(&mut app).id;
    let since = Hidden::Background(generation);
    send(&mut app, Message::Evict { id, since });
    assert_eq!(app.shared.gallery.copies.bytes(), one);

    // It frees the others only after a delay in the settings.
    app.window.focused = false;
    let mut units = |delay| {
        app.shared.config.advanced.gallery.evict_unfocused = delay;
        on_state_change(&mut app.window, &mut app.shared).units()
    };
    assert_eq!(units(None), 0);
    assert_eq!(units(Some(Duration::from_secs(1))), 1);
}

#[test]
fn a_photo_plays_while_the_pointer_rests_on_it() {
    let mut app = showing(&["a.gif", "b.png"], 0);
    let animation = Picture {
        kind: Kind::Animation,
        ..picture(Quality::Sharp, 300)
    };
    made(&mut app, "a.gif", Ok(Some(animation)));
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    rest(&mut app, Some(1));
    assert!(gallery(&mut app).playing.is_none(), "it is a still");
    rest(&mut app, Some(0));
    assert_eq!(gallery(&mut app).playing.as_ref().unwrap().index, 0);
    let (id, hover) = (gallery(&mut app).id, gallery(&mut app).hover);
    let frame = Frame::Image(test_keepalive());
    send(&mut app, Message::Played { id, hover, frame });
    assert!(gallery(&mut app).playing.as_ref().unwrap().frame.is_some());
    let late = Message::Played {
        id,
        hover,
        frame: Frame::Image(test_keepalive()),
    };
    rest(&mut app, None);
    assert!(gallery(&mut app).playing.is_none());
    send(&mut app, late);
    assert!(gallery(&mut app).playing.is_none());
}

#[test]
fn a_changed_folder_is_followed() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    let files = ["b.png", "c.png", "d.png"].map(PathBuf::from).to_vec();
    app.viewer_mut().unwrap().nav.replace_files(files.clone());
    let _ = settle(&mut app.window, &mut app.shared);
    let gallery = gallery(&mut app);
    assert_eq!(*gallery.files, files);
    assert!(gallery.sizes[0].is_some() && gallery.sizes[2].is_none());
    assert!(gallery.reading.is_some());
}

#[test]
fn turning_the_gallery_off_drops_an_open_one() {
    let mut app = showing(&["a.png"], 0);
    app.shared.config.advanced.gallery.enabled = false;
    let _ = on_config_change(&mut app.window, &mut app.shared);
    assert!(app.viewer().unwrap().gallery.is_none());
}

#[test]
fn an_unopened_gallery_holds_nothing() {
    let mut app = viewing_app(&["a.png", "b.png"], 0);
    cache_thumb(&mut app, "b.png", 30, 20);
    send(&mut app, ViewerMessage::Next);
    let _ = on_config_change(&mut app.window, &mut app.shared);
    assert!(app.viewer().unwrap().gallery.is_none());
    assert!(app.shared.gallery.disk().is_none());
    assert_eq!(app.shared.gallery.copies.bytes(), 0);
}

#[test]
fn background_thumbnails_wait_for_what_is_in_view() {
    let mut app = showing(&["a.png", "b.png"], 0);
    let shared = &mut app.shared;
    let viewer = match &mut app.window.session {
        crate::app::state::Session::Viewing(viewer) => viewer,
        crate::app::state::Session::Empty => unreachable!(),
    };
    let mut fire = |viewer: &mut Viewer| {
        viewer.in_flight_thumbs.clear();
        fire_thumbnailer(&shared.pipeline, &mut shared.thumbs, viewer, 3, 800.0, true).len()
    };
    assert_eq!(fire(viewer), 0);
    viewer.gallery.as_mut().unwrap().loading = false;
    assert!(fire(viewer) > 0);
}

#[test]
fn the_sharp_copy_stands_in_for_the_image() {
    let mut app = showing(&["a.png", "b.png"], 0);
    cache_thumb(&mut app, "b.png", 30, 20);
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    click(&mut app, 1);
    let crate::app::state::DisplayedImage::Placeholder(shown) = &app.viewer().unwrap().displayed
    else {
        panic!("a placeholder until the image loads");
    };
    assert_eq!(shown.size, (450, 300));
}

#[test]
fn another_window_gets_its_turn_when_a_job_ends() {
    let first = showing(&["a.png"], 0);
    let second = showing(&["a.png"], 0);
    let (mut app, id) = into_app(first);
    let other = second.window.id;
    let mut window = second.window;
    window.viewer_mut().unwrap().gallery = None;
    app.windows.insert(other, window);
    let _ = crate::app::update(
        &mut app,
        Envelope::Win(other, AppMessage::Gallery(Message::Toggle)),
    );
    let making = app.shared.gallery.start_making("a.png".into());
    let tiles = vec![Visible {
        index: 0,
        size: (300, 200),
    }];
    let list = app.windows[&other].viewer().unwrap();
    let list = list.gallery.as_ref().unwrap().list();
    let viewed = Message::Viewed {
        list,
        tiles,
        scale: 1.0,
    };
    let _ = crate::app::update(&mut app, Envelope::Win(other, AppMessage::Gallery(viewed)));
    let slots = |app: &App| {
        let viewer = app.windows[&other].viewer().unwrap();
        viewer.gallery.as_ref().unwrap().slots
    };
    assert_eq!(slots(&app), 0, "the first window is on it");
    let gallery = app.windows[&id].viewer().unwrap().gallery.as_ref().unwrap();
    let ended = Message::Made {
        id: gallery.id,
        index: 0,
        path: "a.png".into(),
        result: Err(()),
        making: Some(making),
    };
    let _ = crate::app::update(&mut app, Envelope::Win(id, AppMessage::Gallery(ended)));
    assert!(slots(&app) > 0);
}

#[tokio::test]
async fn a_deleted_file_takes_its_copy_along() {
    let mut app = showing(&["a.png", "b.png"], 0);
    made(&mut app, "a.png", Ok(Some(picture(Quality::Sharp, 300))));
    let deleted = ModalMessage::DeleteFinished("a.png".into(), Ok(()), None);
    send(&mut app, deleted);
    assert_eq!(app.shared.gallery.copies.bytes(), 0);
    assert_eq!(*gallery(&mut app).files, [PathBuf::from("b.png")]);
}

#[tokio::test]
async fn deleting_leaves_the_gallery_open_until_nothing_is_left() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 1);
    // One before the image being viewed, that image, and the last one.
    for (gone, left, current) in [
        ("a.png", &["b.png", "c.png"][..], "b.png"),
        ("b.png", &["c.png"], "c.png"),
    ] {
        let deleted = ModalMessage::DeleteFinished(gone.into(), Ok(()), None);
        send(&mut app, deleted);
        assert!(app.window.gallery_open());
        assert_eq!(app.viewer().unwrap().nav.current(), Path::new(current));
        let gallery = gallery(&mut app);
        assert!(gallery.files.iter().eq(left.iter().map(Path::new)));
        assert!(gallery.shown && gallery.sizes.iter().all(Option::is_some));
    }
    let deleted = ModalMessage::DeleteFinished("c.png".into(), Ok(()), None);
    send(&mut app, deleted);
    assert!(matches!(app.window.session, Session::Empty));
}

#[cfg(feature = "video")]
#[tokio::test]
async fn a_video_that_follows_a_deleted_image_waits_behind_the_gallery() {
    let mut app = showing(&["a.png", "b.mp4"], 0);
    let deleted = ModalMessage::DeleteFinished("a.png".into(), Ok(()), None);
    send(&mut app, deleted);
    let session = app.viewer().unwrap().video.session.as_ref();
    assert!(session.is_some_and(|session| !session.playing));
    assert!(app.window.gallery_open());
}

#[tokio::test]
async fn a_renamed_photo_keeps_its_place_size_and_picture() {
    for renamed in [0, 1] {
        let mut app = showing(&["a.png", "b.png", "c.png"], 0);
        let old = gallery(&mut app).files[renamed].clone();
        let sharp = picture(Quality::Sharp, 300);
        made(&mut app, old.to_str().unwrap(), Ok(Some(sharp)));
        let new = PathBuf::from("new.png");
        let finished = ModalMessage::RenameFinished(old.clone(), new.clone(), Ok(()), None);
        send(&mut app, finished);
        assert!(app.window.gallery_open());
        let copies = &app.shared.gallery.copies;
        assert!(copies.picture(&old).is_none());
        assert_eq!(copies.picture(&new).unwrap().quality, Quality::Sharp);
        let gallery = gallery(&mut app);
        assert_eq!(gallery.files[renamed], new);
        assert!(gallery.sizes.iter().all(Option::is_some));
        assert_eq!(gallery.unread(0..3), [0; 0]);
    }
}

/// Rename `old` through the dialog. Returns where it is now and the message that
/// says it's done.
async fn rename(app: &mut TestApp, old: &Path, name: &str) -> (PathBuf, AppMessage) {
    app.window.modal = Some(Modal::Rename {
        target: Target::thumbnail(Source::Fs, old.into()),
        input: name.into(),
        format: None,
    });
    let task = start(app, ModalMessage::CommitRename);
    let done = finish(task).await.into_iter().find_map(|told| match told {
        Envelope::Win(_, done @ AppMessage::Modal(ModalMessage::RenameFinished(..))) => Some(done),
        _ => None,
    });
    let new = old.with_file_name(name);
    assert!(new.exists() && !old.exists());
    (new, done.unwrap())
}

/// What a folder reports of `files`: at once, and when it has gone quiet.
fn reports(files: [&Path; 2]) -> [AppMessage; 2] {
    let files = files.map(|file| file.to_str().unwrap());
    [changed(&files).into(), settled(&files, false).into()]
}

#[tokio::test]
async fn a_renamed_photo_never_goes_blank() {
    for edited in [false, true] {
        // How many of the folder's reports come before the app hears it's done.
        for early in 0..=2 {
            let case = format!("edited: {edited}, {early} early");
            let (_dir, mut app, old) = on_disk().await;
            // The viewer has no image loaded that could be used.
            let (new, done) = rename(&mut app, &old, "a new name.png").await;
            if edited {
                paint(&new, SIZE, NEW, 1);
            }
            let mut steps = reports([&old, &new]).to_vec();
            steps.insert(early, done);
            let mut tasks = Vec::new();
            for step in steps {
                let task = start(&mut app, step);
                let file = gallery(&mut app).files[0].clone();
                assert_eq!(seen(&app, &file), Some(OLD), "{case}");
                for change in changes(task).await {
                    tasks.push(start(&mut app, change));
                    assert_eq!(seen(&app, &file), Some(OLD), "{case}");
                }
            }
            assert_eq!(gallery(&mut app).files[0], new, "{case}");
            assert_eq!(gallery(&mut app).sizes[0], Some(SIZE), "{case}");
            let is_shown = |app: &TestApp| assert!(seen(app, &new).is_some(), "{case}");
            run(&mut app, tasks, is_shown).await;
            view_and_run(&mut app, is_shown).await;
            let expected = if edited { NEW } else { OLD };
            assert_eq!(seen(&app, &new), Some(expected), "{case}");
            assert!(app.shared.gallery.copies.current(&new).is_some());
            assert_eq!(to_load(&app), [&new; 0], "{case}");
        }
    }
}

#[tokio::test]
async fn a_photo_that_takes_another_ones_name_shows_no_picture_of_that() {
    for early in 0..=2 {
        let (_dir, mut app, taken) = on_disk().await;
        // Another program deleted this one, which can't be loaded any more.
        std::fs::remove_file(&taken).unwrap();
        let other = gallery(&mut app).files[1].clone();
        let left = vec![other.clone()];
        app.viewer_mut().unwrap().nav.replace_files(left);
        let _ = settle(&mut app.window, &mut app.shared);
        gallery(&mut app).failed.insert(taken.clone());
        app.shared.gallery.copies.remove(&other);
        assert_eq!(seen(&app, &taken), Some(OLD));

        paint(&other, SIZE, NEW, 1);
        let (new, done) = rename(&mut app, &other, "photo.png").await;
        assert_eq!(new, taken);
        let mut steps = reports([&other, &new]).to_vec();
        steps.insert(early, done);
        let mut tasks = Vec::new();
        for (step, message) in steps.into_iter().enumerate() {
            let task = start(&mut app, message);
            assert!(step < early || seen(&app, &new).is_none(), "{early} early");
            for change in changes(task).await {
                tasks.push(start(&mut app, change));
            }
        }
        run(&mut app, tasks, |_| {}).await;
        view_and_run(&mut app, |_| {}).await;
        assert_eq!(seen(&app, &new), Some(NEW), "{early} early");
    }
}

#[test]
fn the_footer_only_counts() {
    let mut app = showing(&["a.png", "b.png", "c.png"], 0);
    let ui = |app: &TestApp, text: &str| {
        let view = view(&app.window, &app.shared).unwrap();
        iced_test::simulator(view).find(text).is_ok()
    };
    assert!(ui(&app, " 3") && !ui(&app, " 1 / 3"));
    app.shared.config.standard.chrome.footer = false;
    assert!(!ui(&app, " 3"));
}

#[test]
fn the_title_is_the_folder_while_it_is_open() {
    let title = |app: &mut TestApp| {
        let whole = lift(app);
        let title = crate::app::title(&whole, *whole.windows.keys().next().unwrap());
        lower(app, whole);
        title
    };
    let mut app = viewing_app(&["trips/Vacation/a.png", "trips/Vacation/b.png"], 0);
    send(&mut app, Message::Toggle);
    assert_eq!(title(&mut app), "Vacation");
    app.shared.config.standard.chrome.footer = false;
    assert_eq!(title(&mut app), "Vacation  |  2 items");
    send(&mut app, Message::Toggle);
    assert!(title(&mut app).starts_with("a.png  |  1/2  |"));
    app.shared.config.standard.chrome.footer = true;
    assert_eq!(title(&mut app), "a.png");

    // A drive has no folder name.
    let mut app = viewing_app(&["/a.png"], 0);
    send(&mut app, Message::Toggle);
    assert_eq!(title(&mut app), "/");
}

#[test]
fn the_title_is_the_archive_inside_one() {
    use std::io::Write;
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("Scans.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("chapter 1/a.png", options).unwrap();
    zip.write_all(b"not looked at").unwrap();
    zip.finish().unwrap();
    let archive = crate::media::archive::ArchiveIndex::open(&path).unwrap();
    let mut app = viewing_app(&["chapter 1/a.png"], 0);
    app.viewer_mut().unwrap().source = Source::Archive(Arc::new(archive));
    send(&mut app, Message::Toggle);
    let (app, id) = into_app(app);
    assert_eq!(crate::app::title(&app, id), "Scans.zip");
}

#[test]
fn the_toolbar_is_as_tall_with_the_button_as_without() {
    let height = |app: &TestApp| {
        let toolbar = crate::components::toolbar::view(&app.window, &app.shared);
        let mut ui = iced_test::simulator(iced::widget::column![toolbar, "below"]);
        ui.find("below").unwrap().bounds().y
    };
    let mut app = viewing_app(&["a.png"], 0);
    app.shared.config.standard.chrome.gallery_button = false;
    let without = height(&app);
    assert!(without > 0.0);
    app.shared.config.standard.chrome.gallery_button = true;
    assert_eq!(height(&app), without);
    send(&mut app, Message::Toggle);
    assert_eq!(height(&app), without);
}

#[test]
fn the_toolbar_button_follows_the_tabs() {
    let pressed = |app: &TestApp| {
        let toolbar = crate::components::toolbar::view(&app.window, &app.shared);
        let mut ui = iced_test::simulator(toolbar);
        let last_tab = ui.find("Layout").unwrap().bounds();
        // Past the tab's padding and the line, in the middle of the button.
        let x = last_tab.x + last_tab.width + 10.0 + 11.0 + 15.0;
        ui.point_at(iced::Point::new(x, last_tab.center_y()));
        let _ = ui.simulate(iced_test::simulator::click());
        let sent: Vec<AppMessage> = ui.into_messages().collect();
        matches!(sent[..], [AppMessage::Gallery(Message::Toggle)])
    };
    assert!(!pressed(&crate::app::test_support::empty_app()));
    let mut app = viewing_app(&["a.png"], 0);
    assert!(pressed(&app));
    app.shared.config.standard.chrome.gallery_button = false;
    assert!(!pressed(&app));
    app.shared.config.standard.chrome.gallery_button = true;
    app.shared.config.advanced.gallery.enabled = false;
    assert!(!pressed(&app));
}

#[tokio::test]
async fn stepping_does_not_wait_for_an_image_the_gallery_has() {
    let mut app = showing(&["a.png", "b.png"], 0);
    made(&mut app, "b.png", Ok(Some(picture(Quality::Sharp, 300))));
    send(&mut app, Message::Toggle);
    send(&mut app, ViewerMessage::Next);
    assert_eq!(app.viewer().unwrap().nav.cursor(), 1);
}
