//! Opening a file in a window of its own, behind the one it came from.

use iced::{Point, Rectangle, Size, Task, window};

use super::window::{restored_pos_on_monitor, work_area};
use super::{add_window, open_path};
use crate::app::target::Target;
use crate::app::{App, Envelope, Message, OpenMessage, boot, theme};
use crate::media::pipeline::Source;

/// How far each new window is moved down and right from the last, about the
/// height of a title bar, so every title stays in reach.
const CASCADE: f32 = 32.0;

pub(super) fn open(app: &mut App, from: window::Id, target: Target) -> Task<Envelope> {
    let Some(origin) = app.windows.get(&from) else {
        return Task::none();
    };
    let taken: Vec<Point> = app.windows.values().map(|win| win.restored_pos).collect();
    let (size, maximized) = (origin.restored_size, origin.maximized);
    let start = restored_pos_on_monitor(origin);
    let position = free_position(start, size, &taken, work_area(origin));
    #[cfg(windows)]
    let explorer_source = origin.explorer_source;

    let mut config = app.shared.config.clone();
    let geometry = &mut config.managed.window;
    (geometry.width, geometry.height) = (size.width, size.height);
    (geometry.x, geometry.y) = (position.map(|p| p.x), position.map(|p| p.y));
    geometry.maximized = maximized;
    geometry.fullscreen = false;

    let opening_since = iced::time::Instant::now();
    let (id, opened) = add_window(app, &config, |win| {
        #[cfg(windows)]
        {
            win.explorer_source = explorer_source;
        }
        win.opening_since = Some(opening_since);
        win.video_waits = true;
    });
    let opened = opened.map(move |id| Envelope::OpenedBeside { id, from });
    match target.source {
        Source::Fs => {
            let display = &app.shared.config.standard.display;
            let disk = app.shared.pipeline.disk();
            let load = open_path(target.path, display, opening_since, disk);
            Task::batch([opened, Envelope::wrap(id, load)])
        }
        // The archive is already read, so this would finish before there is a
        // window to show it in.
        Source::Archive(index) => {
            let show = Message::Open(OpenMessage::ArchiveEntry(index, target.path));
            opened.chain(Task::done(Envelope::Win(id, show)))
        }
    }
}

/// The window exists: show it, and give the focus back.
pub(super) fn opened(app: &App, id: window::Id, from: window::Id) -> Task<Envelope> {
    let maximized = app.windows.get(&id).is_some_and(|win| win.maximized);
    let background = theme(app, id).palette().background;
    boot::replay_window_state(id, maximized, false, background, Some(from))
}

/// The first step down and right of `origin` that no window is at. Past the
/// end of `area` the steps start over at its corner, where a window also goes
/// if nothing is free. `None` leaves it to the OS, when it never said where the
/// window is.
fn free_position(
    origin: Point,
    size: Size,
    taken: &[Point],
    area: Option<Rectangle>,
) -> Option<Point> {
    if origin == Point::ORIGIN {
        return None;
    }
    let steps = |start: Point| {
        (0..).map(move |step| start + iced::Vector::new(CASCADE, CASCADE) * step as f32)
    };
    let is_free = |spot: &Point| {
        taken
            .iter()
            .all(|other| spot.distance(*other) >= CASCADE / 2.0)
    };
    let Some(area) = area else {
        return steps(origin).skip(1).find(is_free);
    };
    // The size leaves out the title bar and borders.
    let outer = size.expand(Size::new(CASCADE, CASCADE));
    let fits = |spot: &Point| Rectangle::new(*spot, outer).is_within(&area);
    let corner = area.position();
    steps(origin)
        .skip(1)
        .take_while(fits)
        .chain(steps(corner).take_while(fits))
        .find(is_free)
        .or(Some(corner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{actions, archive_source, into_app, viewing_app};
    use crate::app::update::update;

    fn new_window(app: &App, known: &[window::Id]) -> window::Id {
        let mut new = app.windows.keys().filter(|id| !known.contains(id));
        let id = *new.next().expect("a window was added");
        assert!(new.next().is_none());
        id
    }

    fn open_beside(app: &mut App, from: window::Id, target: Target) -> window::Id {
        let known: Vec<_> = app.windows.keys().copied().collect();
        let message = Message::Open(OpenMessage::NewWindow(target));
        let _ = update(app, Envelope::Win(from, message));
        new_window(app, &known)
    }

    const SIZE: Size = Size::new(700.0, 500.0);
    const START: Point = Point::new(100.0, 50.0);

    /// `start` moved by this many steps.
    fn stepped(start: Point, steps: f32) -> Point {
        start + iced::Vector::new(CASCADE, CASCADE) * steps
    }

    #[test]
    fn each_window_goes_to_the_first_free_step() {
        let mut taken = vec![START];
        for step in [1.0, 2.0, 3.0] {
            let position = free_position(START, SIZE, &taken, None).unwrap();
            assert_eq!(position, stepped(START, step));
            taken.push(position);
        }
        // A closed window's place is used again.
        taken.remove(2);
        let position = free_position(START, SIZE, &taken, None);
        assert_eq!(position, Some(stepped(START, 2.0)));
    }

    #[test]
    fn the_steps_start_over_at_the_edge_of_the_screen() {
        // A second monitor, with room for one step.
        let corner = Point::new(-1920.0, 0.0);
        let start = Point::new(-900.0, 300.0);
        let end = stepped(start, 2.5) + iced::Vector::new(SIZE.width, SIZE.height);
        let room = Size::new(end.x - corner.x, end.y - corner.y);
        let area = Some(Rectangle::new(corner, room));
        let mut taken = vec![start];
        for expected in [stepped(start, 1.0), corner, stepped(corner, 1.0)] {
            let position = free_position(start, SIZE, &taken, area).unwrap();
            assert_eq!(position, expected);
            taken.push(position);
        }
    }

    #[test]
    fn a_window_that_fits_nowhere_goes_to_the_corner() {
        let corner = Point::new(0.0, 40.0);
        let small = Some(Rectangle::new(corner, Size::new(600.0, 400.0)));
        assert_eq!(free_position(START, SIZE, &[START], small), Some(corner));
        // Room for one window, and there is one.
        let full = Some(Rectangle::new(corner, Size::new(740.0, 540.0)));
        assert_eq!(free_position(START, SIZE, &[corner], full), Some(corner));
    }

    #[test]
    fn an_unknown_position_is_left_to_the_system() {
        assert_eq!(free_position(Point::ORIGIN, SIZE, &[], None), None);
    }

    #[test]
    fn the_new_window_stays_on_the_screen_of_its_origin() {
        let mut test = viewing_app(&["a.png"], 0);
        // Off every screen, so the nearest one is used.
        test.window.window_pos = Point::new(90_000.0, 90_000.0);
        test.window.restored_pos = test.window.window_pos;
        test.window.restored_size = SIZE;
        let (mut app, from) = into_app(test);
        let area = work_area(&app.windows[&from]);
        assert_eq!(area.is_some(), cfg!(windows));
        let target = Target::thumbnail(Source::Fs, "a.png".into());
        let id = open_beside(&mut app, from, target);
        let win = &app.windows[&id];
        assert_eq!(win.window_size, SIZE);
        assert!(area.is_none_or(|area| area.contains(win.restored_pos)));
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_video_waits_only_in_a_window_opened_behind() {
        use crate::app::update::{complete_navigation, open_viewer};
        use crate::nav::Nav;

        let show = |app: &mut App, id| {
            let files = vec!["a.mp4".into(), "b.mp4".into()];
            let nav = Nav::new(files, std::path::Path::new("a.mp4")).unwrap();
            let (win, shared) = (app.windows.get_mut(&id).unwrap(), &mut app.shared);
            let _ = open_viewer(win, shared, nav, Source::Fs, false, None, None);
        };
        let plays = |app: &App, id| {
            let viewer = app.windows[&id].viewer().unwrap();
            viewer.video.session.as_ref().unwrap().playing
        };
        let (mut app, from) = into_app(viewing_app(&["a.mp4", "b.mp4"], 0));
        show(&mut app, from);
        assert!(plays(&app, from));

        let target = Target::thumbnail(Source::Fs, "a.mp4".into());
        let id = open_beside(&mut app, from, target);
        show(&mut app, id);
        assert!(!plays(&app, id));
        // Only the video it was opened for waits.
        let win = app.windows.get_mut(&id).unwrap();
        let _ = complete_navigation(win, &mut app.shared, 1, true);
        assert!(plays(&app, id));
    }

    #[test]
    fn the_new_window_is_maximized_like_its_origin_but_never_fullscreen() {
        let mut test = viewing_app(&["a.png"], 0);
        test.window.maximized = true;
        test.window.fullscreen = true;
        let (mut app, from) = into_app(test);
        let target = Target::thumbnail(Source::Fs, "a.png".into());
        let id = open_beside(&mut app, from, target);
        assert!(app.windows[&id].maximized);
        assert!(!app.windows[&id].fullscreen);
        assert!(app.windows[&from].viewer().is_some());
    }

    #[tokio::test]
    async fn the_focus_goes_back_before_the_window_is_revealed() {
        use iced::futures::StreamExt;
        use iced_runtime::{Action, window::Action as WindowAction};
        let (mut app, from) = into_app(viewing_app(&["a.png"], 0));
        let target = Target::thumbnail(Source::Fs, "a.png".into());
        let id = open_beside(&mut app, from, target);
        let steps = actions(opened(&app, id, from), move |action| match action {
            Action::Window(WindowAction::SetMode(window, _)) if window == id => Some("show"),
            Action::Window(WindowAction::GainFocus(window)) if window == id => Some("focus"),
            Action::Window(WindowAction::GainFocus(window)) if window == from => Some("back"),
            Action::Window(WindowAction::Run(window, _)) if window == id => Some("run"),
            _ => Some("other"),
        });
        // On Windows it is cloaked first, and filled and uncloaked at the end.
        let expected: &[_] = if cfg!(windows) {
            &["run", "show", "focus", "back", "run", "run"]
        } else {
            &["back"]
        };
        assert_eq!(steps.collect::<Vec<_>>().await, expected);
    }

    #[test]
    fn an_archive_opens_at_the_same_image() {
        let dir = tempfile::tempdir().unwrap();
        let source = archive_source(&dir, &["one.png", "two.png", "three.png"]);
        let (mut app, from) = into_app(viewing_app(&["one.png"], 0));
        // A custom sort moves to the first image only for a freshly opened archive.
        app.shared.config.standard.display.sort_desc = true;
        let target = Target::thumbnail(source.clone(), "two.png".into());
        let id = open_beside(&mut app, from, target);
        let Source::Archive(index) = source else {
            unreachable!()
        };
        let show = Message::Open(OpenMessage::ArchiveEntry(index, "two.png".into()));
        let _ = update(&mut app, Envelope::Win(id, show));
        let win = &app.windows[&id];
        assert!(win.opening_since.is_none());
        let viewer = win.viewer().unwrap();
        assert_eq!(viewer.nav.current(), std::path::Path::new("two.png"));
        assert_eq!(viewer.nav.len(), 3);
        assert!(!viewer.resort_to_first);
    }
}
