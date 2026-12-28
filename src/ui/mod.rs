//! Shared visual primitives and formatting helpers.

pub mod checkerboard;
#[cfg(feature = "folder-panel")]
pub mod cut_name;
pub mod geometry;
pub mod icons;
pub mod image_display;
pub mod image_surface;
pub mod spinner;
pub mod theme;
#[cfg(feature = "video")]
pub mod video_surface;

use iced::{Element, Length};

use crate::i18n::{fl, font};

/// Present `content` as a click-away modal: an opaque backdrop that keeps the
/// app behind inert and dismisses on any outside click, the content framed,
/// centered, and scrollable, with a close X pinned to the top-right corner.
pub fn overlay_card<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    on_close: M,
) -> Element<'a, M> {
    use iced::widget::{Stack, button, center, container, mouse_area, opaque, scrollable};

    let close = button(container(icons::x_lg().size(14)).center(Length::Fill))
        .on_press(on_close.clone())
        .width(Length::Fixed(24.0))
        .height(Length::Fixed(24.0))
        .padding(0)
        .style(theme::icon_button);

    // Frame outside the scroll area so its corners stay put as the content scrolls.
    let frame = container(
        scrollable(content.into()).direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new(),
            horizontal: scrollable::Scrollbar::new(),
        }),
    )
    .style(theme::panel);

    let panel = opaque(Stack::with_children(vec![
        frame.into(),
        container(close)
            .width(Length::Fill)
            .align_x(iced::Alignment::End)
            .padding([6, 16])
            .into(),
    ]));

    opaque(
        mouse_area(
            center(panel)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(4),
        )
        .on_press(on_close),
    )
}

/// A text label in the current language's font.
pub fn text<'a>(content: impl iced::widget::text::IntoFragment<'a>) -> iced::widget::Text<'a> {
    iced::widget::text(content).font(font())
}

/// What a [`text_button`] is for, which decides its size and colors.
#[derive(Debug, Clone, Copy)]
pub enum ButtonKind {
    /// Does something right away, like a button in the settings.
    Action,
    /// One of the pair around a number.
    Step,
    /// The three in dialogs.
    Confirm,
    Delete,
    Cancel,
}

/// At each side of the label on a [`ButtonKind::Action`] button.
pub const ACTION_PADDING: f32 = 12.0;

/// The button for a plain text label.
pub fn text_button<'a, M: 'a>(
    label: impl iced::widget::text::IntoFragment<'a>,
    kind: ButtonKind,
) -> iced::widget::Button<'a, M> {
    use iced::widget::button;

    let style = match kind {
        ButtonKind::Action | ButtonKind::Step => theme::tinted_button,
        ButtonKind::Confirm => button::primary,
        ButtonKind::Delete => button::danger,
        ButtonKind::Cancel => button::secondary,
    };
    let padding = match kind {
        ButtonKind::Action => [3.0, ACTION_PADDING],
        ButtonKind::Step => [1.0, 8.0],
        ButtonKind::Confirm | ButtonKind::Delete | ButtonKind::Cancel => [5.0, 14.0],
    };
    button(text(label).size(13)).padding(padding).style(style)
}

/// `content` with a tooltip that shows once the pointer rests on it.
#[cfg(feature = "folder-panel")]
pub fn with_tip<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    tip: String,
    position: iced::widget::tooltip::Position,
) -> Element<'a, M> {
    use iced::widget::{container, text::Wrapping, tooltip};
    use std::time::Duration;

    /// Tests show it at once instead of waiting.
    const DELAY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });
    const MAX_WIDTH: f32 = 400.0;

    // Names can be long and without a space to wrap at.
    let tip = text(tip).size(13).wrapping(Wrapping::WordOrGlyph);
    tooltip(content, container(tip).max_width(MAX_WIDTH), position)
        .delay(DELAY)
        .gap(4)
        .padding(6)
        .style(theme::panel)
        .into()
}

/// The width `content` takes on one line at `size`.
pub fn text_width(content: &str, size: f32) -> f32 {
    use iced::advanced::text::{self, Paragraph as _};

    let paragraph = <iced::Renderer as text::Renderer>::Paragraph::with_text(text::Text {
        content,
        bounds: iced::Size::INFINITE,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font: font(),
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    });
    // Rounded up, or a label laid out at exactly this width can still wrap.
    paragraph.min_width().ceil() + 1.0
}

/// `content` with its middle cut to "…" where it is wider than `width`. A file
/// name keeps its extension that way.
pub fn shorten_middle(content: &str, size: f32, width: f32) -> String {
    if text_width(content, size) <= width {
        return content.to_string();
    }
    let chars: Vec<char> = content.chars().collect();
    let shortened = |kept: usize| -> String {
        let (start, end) = (kept.div_ceil(2), chars.len() - kept / 2);
        let start = chars[..start].iter();
        start.chain(&['…']).chain(&chars[end..]).collect()
    };
    let lengths: Vec<usize> = (1..chars.len()).collect();
    let fitting = lengths.partition_point(|&kept| text_width(&shortened(kept), size) <= width);
    shortened(fitting)
}

/// The width that shows every label on one line, and never less than `min`.
/// `extra` is what surrounds a label in its row: padding, icons, switches.
pub fn fit_labels<S: AsRef<str>>(
    min: f32,
    extra: f32,
    size: f32,
    labels: impl IntoIterator<Item = S>,
) -> f32 {
    labels.into_iter().fold(min, |width, label| {
        width.max(text_width(label.as_ref(), size) + extra)
    })
}

/// Format image dimensions for display (e.g. "256 × 512 pixels").
pub fn format_dimensions(width: u32, height: u32) -> String {
    fl!(
        "dimensions",
        width = width.to_string(),
        height = height.to_string()
    )
}

/// Format a byte count into a human-readable size string.
pub fn format_file_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    let decimal = |unit: u64| {
        format!("{:.1}", bytes as f64 / unit as f64).replace('.', &fl!("decimal-separator"))
    };
    if bytes >= GB {
        fl!("size-gb", size = decimal(GB))
    } else if bytes >= MB {
        fl!("size-mb", size = decimal(MB))
    } else if bytes >= KB {
        fl!("size-kb", size = decimal(KB))
    } else {
        fl!("size-bytes", size = bytes.to_string())
    }
}

/// File-size text for display: "…" while the async probe is pending.
pub fn file_size_label(size: Option<u64>) -> String {
    size.map(format_file_size)
        .unwrap_or_else(|| "…".to_string())
}

#[cfg(test)]
mod tests {
    use iced::widget::button;

    use super::*;
    use crate::app::test_support::draw_at;

    fn pixels(button: iced::widget::Button<'_, ()>) -> Vec<u8> {
        draw_at(button.on_press(()).into(), iced::time::Instant::now()).1
    }

    #[test]
    fn dialog_buttons_have_the_colors_of_their_role() {
        type Style = fn(&iced::Theme, button::Status) -> button::Style;
        let roles: [(ButtonKind, Style); 3] = [
            (ButtonKind::Confirm, button::primary),
            (ButtonKind::Delete, button::danger),
            (ButtonKind::Cancel, button::secondary),
        ];
        for (kind, style) in roles {
            let plain = button(text("Rename").size(13));
            let plain = plain.padding([5, 14]).style(style);
            assert!(pixels(text_button("Rename", kind)) == pixels(plain));
        }
    }

    #[test]
    fn buttons_in_the_settings_keep_their_size() {
        for (kind, padding) in [(ButtonKind::Action, [3, 12]), (ButtonKind::Step, [1, 8])] {
            let plain = button(text("Clear").size(13)).padding(padding);
            let button = text_button("Clear", kind).style(button::secondary);
            assert!(pixels(button) == pixels(plain.style(button::secondary)));
        }
    }

    #[cfg(feature = "folder-panel")]
    #[test]
    fn a_long_tooltip_wraps_and_stays_in_the_window() {
        use crate::app::test_support::tip_at;
        use iced::{Point, Size, widget::tooltip::Position};

        let bounds = |tip: &str, window| {
            let label = with_tip::<()>(text("name"), tip.to_owned(), Position::Bottom);
            tip_at(label, window, Point::new(5.0, 5.0)).unwrap()
        };
        let line = bounds("short", Size::new(800.0, 600.0)).height;
        for long in ["word ".repeat(40), "x".repeat(200)] {
            for width in [160.0, 800.0] {
                let tip = bounds(&long, Size::new(width, 600.0));
                assert!(tip.height > 2.5 * line, "{width}: {tip:?}");
                // With its padding around it.
                assert!(tip.x >= 6.0, "{width}: {tip:?}");
                assert!(tip.x + tip.width <= width - 6.0, "{width}: {tip:?}");
            }
        }
    }

    #[test]
    fn a_long_text_loses_its_middle() {
        assert_eq!(shorten_middle("a.png", 13.0, 200.0), "a.png");
        let long = format!("start{}end.png", "x".repeat(200));
        let short = shorten_middle(&long, 13.0, 200.0);
        assert!(text_width(&short, 13.0) <= 200.0);
        assert!(short.starts_with("start") && short.ends_with("end.png"));
        // As much as fits is kept.
        assert!(text_width(&short, 13.0) > 180.0);
        assert_eq!(shorten_middle(&long, 13.0, 0.0), "…");
    }

    #[test]
    fn labels_widen_a_menu_only_past_its_minimum() {
        assert_eq!(fit_labels(200.0, 24.0, 13.0, ["Auto"]), 200.0);
        let long = "a label far too long for the usual menu width";
        let width = fit_labels(200.0, 24.0, 13.0, ["Auto", long]);
        assert_eq!(width, text_width(long, 13.0) + 24.0);
        assert!(width > 200.0);
    }

    #[test]
    fn format_file_size_covers_all_units() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(1023), "1023 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(2 * 1024 * 1024), "2.0 MB");
        assert_eq!(format_file_size(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn file_size_label_shows_ellipsis_while_pending() {
        assert_eq!(file_size_label(None), "…");
        assert_eq!(file_size_label(Some(2048)), "2.0 KB");
    }
}
