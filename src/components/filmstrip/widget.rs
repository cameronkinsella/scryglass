//! Filmstrip widget: horizontal strip of image thumbnails for navigation.
//!
//! Virtualized: only the items near the scroll position are materialized;
//! fixed-width spacers stand in for everything off-screen, so a directory
//! of ten thousand files costs the same as a dozen. Thumbnails come from
//! the viewer's thumb cache (filled by decodes and EXIF probes). Files
//! without a cached thumb yet show a quiet placeholder square.

use std::ops::Range;
use std::path::{Path, PathBuf};

use iced::widget::{Stack, button, container, image, mouse_area, row, scrollable, space};
use iced::{Element, Length, Padding};

use crate::app::FilmstripMessage;
use crate::app::state::Thumb;
use crate::media::cache::ImageCache;
use crate::ui::theme;

/// Thumbnail size in logical pixels.
const THUMB_SIZE: f32 = 60.0;

/// Button padding around each thumbnail.
const ITEM_PADDING: f32 = 2.0;

/// Gap between items.
const SPACING: f32 = 2.0;

/// Horizontal stride of one filmstrip cell (button + gap).
pub const STRIDE: f32 = THUMB_SIZE + 2.0 * ITEM_PADDING + SPACING;

/// Extra items materialized on each side of the visible window, so quick
/// scrolls don't reveal blank cells.
const OVERSCAN: usize = 8;

/// Padding on each side of the strip (the container inset). The scroll math
/// runs in the real scrollable width, not the full window.
const SIDE_INSET: f32 = 4.0;

/// The scrollable's real width: the viewport minus both side insets.
fn usable_width(viewport_w: f32) -> f32 {
    (viewport_w - 2.0 * SIDE_INSET).max(0.0)
}

/// Opacity of the other thumbnails while one is marked: faint enough to stand
/// back at a glance, and still recognizable.
const DIMMED: f32 = 0.35;

/// Room kept below the cells for the horizontal scrollbar, so it doesn't
/// cover the cursor cell's bottom border. Also kept when everything fits, or the
/// strip would change height from folder to folder.
const SCROLLBAR_CLEARANCE: f32 = 6.0;

/// Index range of filmstrip items worth materializing for the given
/// scroll offset and viewport width.
pub fn visible_range(scroll_x: f32, viewport_w: f32, len: usize) -> Range<usize> {
    if len == 0 {
        return 0..0;
    }
    // A rescan can shrink the list under a stored far-right scroll offset,
    // and an unclamped first would invert the range and panic the cell slice.
    let first = ((scroll_x / STRIDE).max(0.0) as usize).min(len);
    let count = (viewport_w / STRIDE).ceil() as usize + 1;
    let start = first.saturating_sub(OVERSCAN);
    let end = (first + count + OVERSCAN).min(len);
    start..end
}

/// Whether the cursor's cell overlaps the visible viewport (overscan
/// excluded) at this scroll offset.
pub fn cursor_on_screen(scroll_x: f32, cursor: usize, viewport_w: f32) -> bool {
    let view_left = scroll_x;
    let view_right = scroll_x + usable_width(viewport_w);
    let cell_left = cursor as f32 * STRIDE;
    let cell_right = cell_left + STRIDE;
    cell_right > view_left && cell_left < view_right
}

/// Scroll offset that horizontally centers `index` in the strip.
pub fn centering_offset(index: usize, viewport_w: f32) -> f32 {
    (index as f32 * STRIDE - (usable_width(viewport_w) - STRIDE) / 2.0).max(0.0)
}

/// Furthest the strip can scroll: content width past the usable width, or
/// zero when everything fits.
fn max_scroll(len: usize, viewport_w: f32) -> f32 {
    (len as f32 * STRIDE - usable_width(viewport_w)).max(0.0)
}

/// Scroll offset for opening at `cursor`: stay at the left if the cursor's
/// cell already fits there, otherwise center it, never past the end (so a
/// near-end open lands flush right).
pub fn open_offset(cursor: usize, viewport_w: f32, len: usize) -> f32 {
    if (cursor as f32 + 1.0) * STRIDE <= usable_width(viewport_w) {
        0.0
    } else {
        centering_offset(cursor, viewport_w).min(max_scroll(len, viewport_w))
    }
}

/// Scroll offset that centers `cursor` on screen, clamped so it never scrolls
/// past either end. Near the start or end the cursor sits off-center because
/// there's nothing more to scroll to.
pub fn center_offset(cursor: usize, viewport_w: f32, len: usize) -> f32 {
    centering_offset(cursor, viewport_w).min(max_scroll(len, viewport_w))
}

/// Scroll offset after the strip's width changes: shifted by half the delta
/// so the view grows or shrinks evenly on both sides instead of only at the
/// right edge, clamped to the new scroll range.
pub fn resized_offset(scroll_x: f32, old_w: f32, new_w: f32, len: usize) -> f32 {
    (scroll_x - (new_w - old_w) / 2.0).clamp(0.0, max_scroll(len, new_w))
}

/// Smallest change from `scroll_x` that keeps `cursor`'s cell fully on
/// screen: unchanged if it already is, otherwise its near edge pinned to the
/// matching viewport edge.
pub fn keep_visible_offset(scroll_x: f32, cursor: usize, viewport_w: f32, len: usize) -> f32 {
    let usable = usable_width(viewport_w);
    let cell_start = cursor as f32 * STRIDE;
    let cell_end = cell_start + STRIDE;
    let moved = if cell_start < scroll_x {
        cell_start
    } else if cell_end > scroll_x + usable {
        cell_end - usable
    } else {
        scroll_x
    };
    moved.clamp(0.0, max_scroll(len, viewport_w))
}

/// Render the filmstrip: a virtualized, horizontally scrollable thumbnail row.
/// `marked` is the file an open menu or dialog is about.
#[allow(clippy::too_many_arguments)]
pub fn filmstrip<'a>(
    window: iced::window::Id,
    files: &'a [PathBuf],
    cursor: usize,
    source: &'a crate::media::pipeline::Source,
    thumbs: &'a ImageCache<Thumb>,
    scroll_x: f32,
    viewport_w: f32,
    marked: Option<&Path>,
) -> Element<'a, FilmstripMessage> {
    let range = visible_range(scroll_x, viewport_w, files.len());

    let mut cells: Vec<Element<'a, FilmstripMessage>> = Vec::with_capacity(range.len() + 3);

    // Center the strip when the thumbnails don't fill it.
    let content_w = files.len() as f32 * STRIDE;
    let inner_w = usable_width(viewport_w);
    if content_w < inner_w {
        cells.push(
            space::horizontal()
                .width(Length::Fixed((inner_w - content_w) / 2.0))
                .into(),
        );
    }

    if range.start > 0 {
        cells.push(
            space::horizontal()
                .width(Length::Fixed(range.start as f32 * STRIDE))
                .into(),
        );
    }

    // A filesystem thumb key is the file's own path, so peek borrows it
    // instead of rebuilding an owned key per cell on every redraw. Archive
    // entries genuinely need the joined key.
    let archive = match source {
        crate::media::pipeline::Source::Archive(index) => Some(index.archive_path.as_path()),
        crate::media::pipeline::Source::Fs => None,
    };
    // With the marked cell out of sight, there is nothing to stand back for.
    let marked = marked.filter(|marked| files[range.clone()].iter().any(|file| file == marked));
    for (i, path) in files[range.clone()].iter().enumerate() {
        let index = range.start + i;
        let is_marked = marked == Some(path);
        let dimmed = marked.is_some() && !is_marked;

        let thumb = match archive {
            None => thumbs.peek(path),
            Some(base) => thumbs.peek(&base.join(path)),
        };
        let content: Element<'a, FilmstripMessage> = match thumb {
            Some(thumb) => image(thumb.handle.clone())
                .content_fit(iced::ContentFit::Cover)
                .opacity(if dimmed { DIMMED } else { 1.0 })
                .width(Length::Fixed(THUMB_SIZE))
                .height(Length::Fixed(THUMB_SIZE))
                .into(),
            None => container(space::horizontal())
                .width(Length::Fixed(THUMB_SIZE))
                .height(Length::Fixed(THUMB_SIZE))
                .style(theme::thumb_placeholder)
                .into(),
        };

        let content = if is_marked {
            let light = container(space::horizontal())
                .width(Length::Fixed(THUMB_SIZE))
                .height(Length::Fixed(THUMB_SIZE))
                .style(theme::thumb_light);
            Stack::with_children([content, light.into()]).into()
        } else {
            content
        };

        let cell = button(content)
            .on_press(FilmstripMessage::Clicked(index))
            .padding(ITEM_PADDING)
            .style(match (index == cursor, marked.is_some()) {
                (true, _) if dimmed => theme::thumb_current_dimmed,
                (true, _) => theme::thumb_current,
                (false, true) => theme::thumb_still,
                (false, false) => theme::thumb,
            });
        let cell = mouse_area(cell)
            .on_right_press(FilmstripMessage::Menu(path.clone()))
            .on_middle_press(FilmstripMessage::OpenInNewWindow(path.clone()));

        // The gap is baked into each cell so item positions stay exactly
        // index * STRIDE. Virtualization depends on it.
        cells.push(
            container(cell)
                .padding(Padding {
                    top: 0.0,
                    right: SPACING,
                    bottom: 0.0,
                    left: 0.0,
                })
                .into(),
        );
    }

    if range.end < files.len() {
        cells.push(
            space::horizontal()
                .width(Length::Fixed((files.len() - range.end) as f32 * STRIDE))
                .into(),
        );
    }

    let strip = container(row(cells)).padding(Padding {
        bottom: SCROLLBAR_CLEARANCE,
        ..Padding::ZERO
    });

    let scroll = scrollable(strip)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(4).scroller_width(4),
        ))
        .id(filmstrip_id(window))
        .on_scroll(|viewport| FilmstripMessage::Scrolled(viewport.absolute_offset().x))
        .width(Length::Fill);

    // Vertical wheel scrolls the strip horizontally.
    let scrollable_area = mouse_area(scroll).on_scroll(|delta| {
        let y = match delta {
            iced::mouse::ScrollDelta::Lines { y, .. } => y,
            iced::mouse::ScrollDelta::Pixels { y, .. } => y / 60.0,
        };
        FilmstripMessage::Scroll(y)
    });

    container(scrollable_area)
        .width(Length::Fill)
        .padding(Padding {
            top: 2.0,
            right: 4.0,
            bottom: 2.0,
            left: 4.0,
        })
        .into()
}

/// Per-window widget ID for the filmstrip scrollable (for programmatic
/// scrolling). Keyed by the window so an operation only scrolls its own strip.
pub fn filmstrip_id(window: iced::window::Id) -> iced::widget::Id {
    iced::widget::Id::from(format!("filmstrip_scroll-{window:?}"))
}

#[cfg(test)]
mod tests {
    use iced::mouse::{self, Button};
    use iced_test::simulator;

    use super::*;
    use crate::media::pipeline::Source;

    /// What the strip reports for a click on the middle of thumbnail `index`.
    fn click(index: usize, mouse_button: Button, marked: Option<&Path>) -> Vec<FilmstripMessage> {
        let files: Vec<PathBuf> = (0..20).map(|i| format!("{i}.png").into()).collect();
        let thumbs = ImageCache::new(1);
        let window = iced::window::Id::unique();
        let strip = filmstrip(window, &files, 0, &Source::Fs, &thumbs, 0.0, 800.0, marked);
        let mut ui = simulator(strip);
        let x = SIDE_INSET + index as f32 * STRIDE + STRIDE / 2.0;
        ui.point_at(iced::Point::new(x, 2.0 + STRIDE / 2.0));
        let _ = ui.simulate([
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse_button)),
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse_button)),
        ]);
        ui.into_messages().collect()
    }

    #[test]
    fn each_button_acts_on_the_thumbnail_under_it() {
        // Marking one, as an open menu does, changes nothing about that.
        for marked in [None, Some(Path::new("3.png")), Some(Path::new("5.png"))] {
            assert!(matches!(
                click(3, Button::Left, marked).as_slice(),
                [FilmstripMessage::Clicked(3)]
            ));
            assert!(matches!(
                click(3, Button::Right, marked).as_slice(),
                [FilmstripMessage::Menu(path)] if path == Path::new("3.png")
            ));
            assert!(matches!(
                click(3, Button::Middle, marked).as_slice(),
                [FilmstripMessage::OpenInNewWindow(path)] if path == Path::new("3.png")
            ));
        }
    }

    #[test]
    fn the_strip_has_one_height_with_and_without_a_scrollbar() {
        let height = |count: usize| {
            let files: Vec<PathBuf> = (0..count).map(|i| format!("{i}.png").into()).collect();
            let thumbs = ImageCache::new(1);
            let window = iced::window::Id::unique();
            let strip = filmstrip(window, &files, 0, &Source::Fs, &thumbs, 0.0, 800.0, None);
            let page = iced::widget::column![strip, iced::widget::text("below")];
            simulator(page).find("below").unwrap().bounds().y
        };
        assert_eq!(height(2), height(50));
    }

    #[test]
    fn visible_range_at_origin_covers_first_screen_plus_overscan() {
        let range = visible_range(0.0, 800.0, 1000);
        assert_eq!(range.start, 0);
        // ceil(800 / 66) + 1 = 14 items on screen, plus trailing overscan.
        assert_eq!(range.end, 14 + OVERSCAN);
    }

    #[test]
    fn visible_range_scrolled_includes_overscan_on_both_sides() {
        let scroll = 20.0 * STRIDE;
        let range = visible_range(scroll, 660.0, 1000);
        assert_eq!(range.start, 20 - OVERSCAN);
        // 11 on screen
        assert_eq!(range.end, 20 + 11 + OVERSCAN);
    }

    #[test]
    fn visible_range_clamps_to_len() {
        let range = visible_range(0.0, 10_000.0, 5);
        assert_eq!(range, 0..5);
        assert_eq!(visible_range(0.0, 800.0, 0), 0..0);
    }

    #[test]
    fn visible_range_survives_a_list_shrunk_under_the_scroll() {
        // A far-right scroll whose directory shrank to 20 files behind it.
        // The range must stay well formed or the cell slice panics.
        let range = visible_range(59_037.0, 800.0, 20);
        assert!(range.start <= range.end);
        assert_eq!(range.end, 20);
    }

    #[test]
    fn cursor_on_screen_sees_the_left_aligned_cursor() {
        assert!(cursor_on_screen(0.0, 0, 800.0));
        assert!(cursor_on_screen(0.0, 5, 800.0));
    }

    #[test]
    fn cursor_on_screen_is_false_when_scrolled_away() {
        // Cursor 50 is far right of a viewport pinned at the left.
        assert!(!cursor_on_screen(0.0, 50, 800.0));
        // Scroll onto it and it's visible again.
        assert!(cursor_on_screen(50.0 * STRIDE, 50, 800.0));
        // ...and cursor 0 has fallen off the left edge.
        assert!(!cursor_on_screen(50.0 * STRIDE, 0, 800.0));
    }

    #[test]
    fn centering_offset_clamps_at_start() {
        assert_eq!(centering_offset(0, 800.0), 0.0);
        assert_eq!(centering_offset(1, 800.0), 0.0);
    }

    #[test]
    fn centering_offset_centers_middle_items() {
        let offset = centering_offset(100, 800.0);
        // Centered: the cell midpoint sits at the usable-width midpoint.
        assert_eq!(
            offset,
            100.0 * STRIDE - (usable_width(800.0) - STRIDE) / 2.0
        );
    }

    #[test]
    fn max_scroll_is_zero_when_everything_fits() {
        assert_eq!(max_scroll(5, 800.0), 0.0);
        assert_eq!(max_scroll(20, 800.0), 20.0 * STRIDE - usable_width(800.0));
    }

    #[test]
    fn open_offset_stays_left_when_the_cursor_fits() {
        assert_eq!(open_offset(3, 800.0, 1000), 0.0);
    }

    #[test]
    fn open_offset_centers_a_deep_cursor() {
        assert_eq!(open_offset(100, 800.0, 1000), centering_offset(100, 800.0));
    }

    #[test]
    fn open_offset_lands_flush_right_near_the_end() {
        let len = 50;
        assert_eq!(open_offset(len - 1, 800.0, len), max_scroll(len, 800.0));
    }

    #[test]
    fn center_offset_clamps_at_the_start() {
        // The first cursor can't scroll left of zero.
        assert_eq!(center_offset(0, 800.0, 1000), 0.0);
    }

    #[test]
    fn center_offset_clamps_at_the_end() {
        let len = 1000;
        assert_eq!(center_offset(len - 1, 800.0, len), max_scroll(len, 800.0));
    }

    #[test]
    fn center_offset_centers_a_mid_list_cursor() {
        // A cursor in the deep middle lands roughly centered, not at an edge.
        let centered = center_offset(500, 800.0, 1000);
        assert!(centered > 0.0 && centered < max_scroll(1000, 800.0));
        let cell_mid = 500.0 * STRIDE + STRIDE / 2.0;
        assert!((cell_mid - (centered + usable_width(800.0) / 2.0)).abs() < STRIDE);
    }

    #[test]
    fn a_width_change_reveals_the_strip_evenly() {
        // Widening by 200 shifts the view left by 100: half the new width
        // appears on each side.
        assert_eq!(resized_offset(500.0, 800.0, 1000.0, 1000), 400.0);
        // Shrinking shifts back symmetrically.
        assert_eq!(resized_offset(400.0, 1000.0, 800.0, 1000), 500.0);
        // Clamped at the ends.
        assert_eq!(resized_offset(30.0, 800.0, 1000.0, 1000), 0.0);
    }

    #[test]
    fn keep_visible_holds_an_on_screen_cursor_then_pins_the_edge() {
        let scroll = 10.0 * STRIDE;
        // Already on screen: no scroll.
        assert_eq!(keep_visible_offset(scroll, 12, 800.0, 1000), scroll);
        // Off the right edge: pin its far edge, far less than centering.
        let pinned = keep_visible_offset(0.0, 13, 800.0, 1000);
        assert_eq!(pinned, 14.0 * STRIDE - usable_width(800.0));
        assert!(pinned < center_offset(13, 800.0, 1000));
    }
}
