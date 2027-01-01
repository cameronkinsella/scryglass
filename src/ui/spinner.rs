//! Loading spinner: a small rotating arc drawn on a canvas.
//!
//! It only needs to know when its load started. When it appears, its angle and
//! the redraws it asks for all follow from that.

use std::time::Duration;

use iced::time::Instant;
use iced::widget::canvas::{self, Canvas, Path, Stroke};
use iced::{Element, Event, Length, Radians, Rectangle, Renderer, Size, Theme, mouse, window};

use crate::ui::theme;

/// Diameter of the spinner in logical pixels.
const SIZE: f32 = 40.0;

/// Revolutions per second.
const SPEED: f32 = 1.1;

/// Grace period before a spinner appears, so fast loads finish without any
/// flash of UI.
pub const SPINNER_DELAY: Duration = Duration::from_millis(150);

/// Time between two frames of a spinner. Not just the next frame: in mailbox
/// mode iced isn't held to the display's refresh rate and would redraw nonstop.
const FRAME_TIME: Duration = Duration::from_millis(33);

/// When the spinner of a load that started at `since` needs to be drawn again.
pub fn next_redraw(since: Instant, now: Instant) -> Instant {
    let appears = since + SPINNER_DELAY;
    if now < appears {
        appears
    } else {
        now + FRAME_TIME
    }
}

/// The arc for a load that started at `since`, or `None` during the delay.
pub fn arc(
    renderer: &Renderer,
    app_theme: &Theme,
    size: Size,
    since: Instant,
    now: Instant,
) -> Option<canvas::Geometry> {
    let elapsed = now.saturating_duration_since(since);
    if elapsed < SPINNER_DELAY {
        return None;
    }
    let mut frame = canvas::Frame::new(renderer, size);
    let center = frame.center();
    // Stroke scales with the spinner so the footer-sized one stays legible.
    let stroke_width = (size.width.min(size.height) / 11.0).clamp(2.0, 3.5);
    let radius = size.width.min(size.height) / 2.0 - stroke_width;

    let turns = elapsed.as_secs_f32() * SPEED;
    let start = Radians(turns * std::f32::consts::TAU);
    // A 270° arc reads clearly as "busy".
    let end = start + Radians(1.5 * std::f32::consts::PI);

    let path = Path::new(|b| {
        b.arc(canvas::path::Arc {
            center,
            radius,
            start_angle: start,
            end_angle: end,
        });
    });

    frame.stroke(
        &path,
        Stroke::default()
            .with_width(stroke_width)
            .with_color(theme::tokens(app_theme).accent),
    );
    Some(frame.into_geometry())
}

struct Spinner {
    since: Instant,
}

impl<Message> canvas::Program<Message> for Spinner {
    /// The time of the frame being drawn.
    type State = Option<Instant>;

    fn update(
        &self,
        now: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(at)) = event else {
            return None;
        };
        *now = Some(*at);
        Some(canvas::Action::request_redraw_at(next_redraw(
            self.since, *at,
        )))
    }

    fn draw(
        &self,
        now: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        now.and_then(|now| arc(renderer, theme, bounds.size(), self.since, now))
            .into_iter()
            .collect()
    }
}

/// A spinner for a load that started at `since`.
pub fn spinner<'a, Message: 'a>(since: Instant) -> Element<'a, Message> {
    spinner_sized(since, SIZE)
}

/// A spinner with a caller-chosen diameter (e.g. footer-sized).
pub fn spinner_sized<'a, Message: 'a>(since: Instant, size: f32) -> Element<'a, Message> {
    Canvas::new(Spinner { since })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::draw_at;
    use iced::window::RedrawRequest;

    #[test]
    fn it_appears_after_the_delay_and_then_moves_at_its_own_pace() {
        let since = Instant::now();
        let at = |after| draw_at(spinner::<()>(since), since + after);
        let blank = at(Duration::ZERO).1;
        assert!(blank.chunks(4).all(|pixel| pixel == &blank[..4]));

        let almost = SPINNER_DELAY - Duration::from_millis(1);
        for early in [Duration::ZERO, almost] {
            let due = RedrawRequest::At(since + SPINNER_DELAY);
            assert_eq!(at(early), (due, blank.clone()));
        }
        let mut last = blank;
        for shown in [SPINNER_DELAY, SPINNER_DELAY + FRAME_TIME] {
            let (next, pixels) = at(shown);
            assert_eq!(next, RedrawRequest::At(since + shown + FRAME_TIME));
            assert_ne!(pixels, last);
            last = pixels;
        }
    }
}
