use super::*;
use crate::app::test_support::{TestApp, cache_thumb, draw_at, into_app, viewing_app};
use crate::app::{
    App, ContextMenuMessage, Envelope, ModalMessage, OpenMessage, ToolbarMessage, ViewerMessage,
};
use crate::ui::image_surface::test_keepalive;
use crate::ui::spinner::SPINNER_DELAY;
#[cfg(feature = "video")]
use widget::Badge;

fn send(app: &mut TestApp, message: impl Into<AppMessage>) {
    let mut whole = lift(app);
    let id = *whole.windows.keys().next().unwrap();
    let _ = crate::app::update(&mut whole, Envelope::Win(id, message.into()));
    lower(app, whole);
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
            assert!(app.window.gallery_open());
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
