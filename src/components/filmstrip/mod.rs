use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum Message {
    Clicked(usize),
    /// Open the menu on this file.
    Menu(PathBuf),
    OpenInNewWindow(PathBuf),
    Scroll(f32),
    Scrolled(f32),
    SettleCheck,
}
use std::time::Duration;

use iced::Element;
use iced::Task;

use crate::app::state::Viewer;
use crate::app::target::Target;
use crate::app::update::{complete_navigation, fire_thumbnailer};
use crate::app::{Message as AppMessage, OpenMessage, Shared, Window};
use crate::components::context_menu;

/// How long the filmstrip must stop scrolling before the visible row claims
/// the thumbnail lane.
const SETTLE: Duration = Duration::from_millis(100);

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let Some(viewer) = win.viewer() else {
        return iced::widget::row![].into();
    };

    widget::filmstrip(
        win.id,
        viewer.nav.files(),
        viewer.nav.cursor(),
        &viewer.source,
        &shared.thumbs,
        viewer.filmstrip_scroll_x,
        win.window_size.width,
        win.marked_thumbnail(),
    )
    .map(AppMessage::Filmstrip)
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::Scroll(delta_y) => {
            let offset = iced::widget::scrollable::AbsoluteOffset {
                x: -delta_y * 60.0,
                y: 0.0,
            };
            iced::widget::operation::scroll_by(widget::filmstrip_id(win.id), offset)
        }

        Message::Scrolled(x) => {
            let window_w = win.strip_width();
            let show = shared.config.standard.chrome.filmstrip;
            let pipeline = shared.pipeline.clone();
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            viewer.filmstrip_scroll_x = x;
            if widget::cursor_on_screen(x, viewer.nav.cursor(), window_w) {
                // Restart the cursor fan only if it drained, so repeated scroll
                // events don't pile on extra chains.
                if viewer.in_flight_thumbs.is_empty() {
                    Task::batch(fire_thumbnailer(
                        &pipeline,
                        &mut shared.thumbs,
                        viewer,
                        3,
                        window_w,
                        show,
                    ))
                } else {
                    Task::none()
                }
            } else {
                viewer.filmstrip_scrolled_at = iced::time::Instant::now();
                // Arm one settle check at a time. It reschedules itself.
                if viewer.visible_settle_pending {
                    Task::none()
                } else {
                    viewer.visible_settle_pending = true;
                    settle_after(SETTLE)
                }
            }
        }

        Message::SettleCheck => {
            let window_w = win.strip_width();
            let show = shared.config.standard.chrome.filmstrip;
            let pipeline = shared.pipeline.clone();
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            viewer.visible_settle_pending = false;
            let elapsed = viewer.filmstrip_scrolled_at.elapsed();
            if elapsed < SETTLE {
                viewer.visible_settle_pending = true;
                return settle_after(SETTLE - elapsed);
            }
            if widget::cursor_on_screen(viewer.filmstrip_scroll_x, viewer.nav.cursor(), window_w) {
                return Task::none();
            }
            pipeline.bump_thumb_generation();
            viewer.in_flight_thumbs.clear();
            Task::batch(fire_thumbnailer(
                &pipeline,
                &mut shared.thumbs,
                viewer,
                3,
                window_w,
                show,
            ))
        }

        Message::Clicked(index) if win.modifiers.command() => {
            let file = win.viewer().and_then(|v| v.nav.files().get(index).cloned());
            match file {
                Some(path) => update(win, shared, Message::OpenInNewWindow(path)),
                None => Task::none(),
            }
        }

        Message::Clicked(index) => complete_navigation(win, shared, index, true),

        Message::Menu(path) => match win.viewer() {
            Some(viewer) => {
                let target = Target::thumbnail(viewer.source.clone(), path);
                context_menu::update(win, shared, context_menu::Message::ShowFile(target))
            }
            None => Task::none(),
        },

        Message::OpenInNewWindow(path) => match win.viewer() {
            Some(viewer) => {
                let target = Target::thumbnail(viewer.source.clone(), path);
                Task::done(AppMessage::Open(OpenMessage::NewWindow(target)))
            }
            None => Task::none(),
        },
    }
}

/// Move the filmstrip to `offset`: the model half (`filmstrip_scroll_x`,
/// which drives thumbnail virtualization) and the widget half (the iced
/// scroll operation) together, so they never desync.
pub(crate) fn scroll_strip(
    viewer: &mut Viewer,
    window_id: iced::window::Id,
    offset: f32,
) -> Task<AppMessage> {
    viewer.filmstrip_scroll_x = offset;
    iced::widget::operation::scroll_to(
        filmstrip_id(window_id),
        iced::widget::scrollable::AbsoluteOffset { x: offset, y: 0.0 },
    )
}

/// Position a strip shown mid-session on the cursor, as opening the directory
/// with the strip already on would.
pub(crate) fn show_at_cursor(win: &mut Window) -> Task<AppMessage> {
    let width = win.strip_width();
    let id = win.id;
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let offset = open_offset(viewer.nav.cursor(), width, viewer.nav.len());
    scroll_strip(viewer, id, offset)
}

/// Scroll a strip that is back on screen to where the model has it. Hiding the
/// strip drops the widget, and its scroll position with it.
pub(crate) fn restore(win: &mut Window, shared: &Shared) -> Task<AppMessage> {
    if !shared.config.standard.chrome.filmstrip {
        return Task::none();
    }
    let id = win.id;
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let offset = viewer.filmstrip_scroll_x;
    scroll_strip(viewer, id, offset)
}

/// A one-shot task that fires a settle check after `delay`. Lazy so it never
/// builds a timer until iced runs it.
fn settle_after(delay: Duration) -> Task<AppMessage> {
    Task::perform(
        async move {
            tokio::time::sleep(delay).await;
        },
        |_| AppMessage::Filmstrip(Message::SettleCheck),
    )
}

pub(crate) use widget::{
    center_offset, cursor_on_screen, filmstrip_id, keep_visible_offset, open_offset,
    resized_offset, visible_range,
};
mod widget;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{finish, viewing_app};
    use iced::keyboard::Modifiers;

    #[test]
    fn scrolled_records_the_offset() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(&mut app.window, &mut app.shared, Message::Scrolled(120.0));
        assert_eq!(app.viewer().unwrap().filmstrip_scroll_x, 120.0);
    }

    #[test]
    fn scroll_strip_moves_the_model_with_the_widget() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let id = app.window.id;
        let _ = scroll_strip(app.viewer_mut().unwrap(), id, 240.0);
        assert_eq!(app.viewer().unwrap().filmstrip_scroll_x, 240.0);
    }

    #[test]
    fn clicking_opens_the_target_instantly() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        let _ = update(&mut app.window, &mut app.shared, Message::Clicked(2));
        // The cursor jumps straight to the clicked frame (no deferred wait).
        assert_eq!(app.viewer().unwrap().nav.cursor(), 2);
    }

    /// The file a message asks to open in a new window.
    async fn opened(app: &mut crate::app::test_support::TestApp, message: Message) -> Vec<PathBuf> {
        let task = update(&mut app.window, &mut app.shared, message);
        let messages = finish(task).await.into_iter();
        messages
            .filter_map(|message| match message {
                AppMessage::Open(OpenMessage::NewWindow(target)) => Some(target.path),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_command_click_or_a_middle_click_opens_a_window_and_stays() {
        let mut app = viewing_app(&["a.png", "b.png", "c.png"], 0);
        let middle = Message::OpenInNewWindow("c.png".into());
        assert_eq!(opened(&mut app, middle).await, [PathBuf::from("c.png")]);

        app.window.modifiers = Modifiers::COMMAND;
        let click = Message::Clicked(1);
        assert_eq!(opened(&mut app, click).await, [PathBuf::from("b.png")]);
        assert!(opened(&mut app, Message::Clicked(9)).await.is_empty());
        assert_eq!(app.viewer().unwrap().nav.cursor(), 0);
    }

    #[test]
    fn a_right_click_opens_the_menu_on_that_file() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::Menu("b.png".into()),
        );
        assert_eq!(app.viewer().unwrap().nav.cursor(), 0);
        assert_eq!(
            app.window.marked_thumbnail(),
            Some(std::path::Path::new("b.png"))
        );
    }

    fn big_app() -> crate::app::test_support::TestApp {
        let ns: Vec<String> = (0..50).map(|i| format!("{i:04}.png")).collect();
        let refs: Vec<&str> = ns.iter().map(String::as_str).collect();
        viewing_app(&refs, 0)
    }

    #[test]
    fn scrolling_the_cursor_off_screen_arms_the_settle() {
        let mut app = big_app();
        let _ = update(&mut app.window, &mut app.shared, Message::Scrolled(3000.0));
        assert!(app.viewer().unwrap().visible_settle_pending);
    }

    #[test]
    fn scrolling_with_the_cursor_on_screen_does_not_arm_the_settle() {
        let mut app = big_app();
        // A nudge that leaves cursor 0 still in view.
        let _ = update(&mut app.window, &mut app.shared, Message::Scrolled(10.0));
        assert!(!app.viewer().unwrap().visible_settle_pending);
    }

    #[test]
    fn a_settled_off_screen_scroll_hands_the_lane_to_the_visible_row() {
        let mut app = big_app();
        {
            let v = app.viewer_mut().unwrap();
            v.in_flight_thumbs.insert("stale.png".into());
            v.filmstrip_scroll_x = 3000.0;
            v.filmstrip_scrolled_at = iced::time::Instant::now() - SETTLE * 2;
            v.visible_settle_pending = true;
        }
        let gen_before = app.shared.pipeline.thumb_generation();
        let _ = update(&mut app.window, &mut app.shared, Message::SettleCheck);
        // The stale neighborhood is dropped and a new generation begins.
        assert_eq!(app.shared.pipeline.thumb_generation(), gen_before + 1);
        let v = app.viewer().unwrap();
        assert!(
            !v.in_flight_thumbs
                .contains(std::path::Path::new("stale.png"))
        );
        assert!(!v.visible_settle_pending);
    }

    #[test]
    fn an_unsettled_check_reschedules_without_firing() {
        let mut app = big_app();
        {
            let v = app.viewer_mut().unwrap();
            v.filmstrip_scroll_x = 3000.0;
            // A future timestamp makes `elapsed()` saturate to zero, so the
            // settle is provably unmet whatever the test's runtime: deterministic.
            v.filmstrip_scrolled_at = iced::time::Instant::now() + Duration::from_secs(3600);
            v.visible_settle_pending = true;
        }
        let gen_before = app.shared.pipeline.thumb_generation();
        let _ = update(&mut app.window, &mut app.shared, Message::SettleCheck);
        // Still inside the settle window: re-armed, nothing handed over yet.
        assert!(app.viewer().unwrap().visible_settle_pending);
        assert_eq!(app.shared.pipeline.thumb_generation(), gen_before);
    }
}
