//! How the rows get from one layout to the next. A row is one strip of all the
//! photos in order, running on past both sides of the view, so a photo that
//! changes rows leaves through one side and enters through the other.
//!
//! Only a strip's sideways position and its height ever move, all on one clock.
//! Where photos and rows go follows from those, which keeps the gaps between
//! them the same in every frame.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use iced::animation::Easing;
use iced::{Animation, Point, Rectangle, Size};

use super::layout::{GAP, Layout};

const DURATION: Duration = Duration::from_millis(150);

/// A layout and the part of it on screen.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub layout: &'a Layout,
    pub scroll: f64,
    pub height: f32,
}

impl View<'_> {
    pub fn rows(&self) -> Range<isize> {
        self.layout
            .rows_between(self.scroll, self.scroll + f64::from(self.height))
    }

    /// Where `tile` rests in `row`, relative to the top of the view.
    pub fn rest(&self, row: isize, tile: usize) -> Rectangle {
        let (x, width) = self.layout.span(row, tile);
        let y = (self.layout.row_y(row) - self.scroll) as f32;
        Rectangle::new(
            Point::new(x, y),
            Size::new(width, self.layout.row_height(row)),
        )
    }
}

/// One appearance of a photo on screen. A photo between two rows has two.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub index: usize,
    /// Relative to the top of the view.
    pub bounds: Rectangle,
}

/// Where a row is on screen.
#[derive(Debug, Clone, Copy)]
struct Strip {
    row: isize,
    /// The left edge of the row's first photo.
    x: f32,
    y: f64,
    height: f32,
}

/// How far a row is from its resting position and height.
#[derive(Debug, Clone, Copy, Default)]
struct Offset {
    x: f32,
    height: f32,
}

#[derive(Debug)]
struct Slide {
    rows: BTreeMap<isize, Offset>,
    /// The row the others are stacked from, and how far it is from its place.
    held: isize,
    y: f64,
    progress: Animation<bool>,
}

#[derive(Debug, Default)]
pub struct Motion(Option<Slide>);

impl Motion {
    pub fn is_animating(&self, now: Instant) -> bool {
        self.0
            .as_ref()
            .is_some_and(|slide| slide.progress.is_animating(now))
    }

    pub fn drop_finished(&mut self, now: Instant) {
        if !self.is_animating(now) {
            self.0 = None;
        }
    }

    /// Everything on screen at `now`.
    pub fn tiles(&self, view: View<'_>, now: Instant) -> Vec<Tile> {
        let mut tiles = Vec::new();
        for strip in self.strips(view, now) {
            let y = strip.y as f32;
            for (index, x, width) in view.layout.strip(strip.row, strip.x, strip.height) {
                let bounds = Rectangle::new(Point::new(x, y), Size::new(width, strip.height));
                tiles.push(Tile { index, bounds });
            }
        }
        tiles
    }

    /// Start moving from what `old` showed at `now` to `new`.
    pub fn carry(&mut self, old: View<'_>, new: View<'_>, now: Instant) {
        let strips = self.strips(old, now);
        // With photos added or removed, an index no longer names the same one.
        let (Some(first), Some(last)) = (strips.first(), strips.last()) else {
            return self.0 = None;
        };
        if old.layout.len() != new.layout.len() {
            return self.0 = None;
        }

        let shift = row_shift(old, new);
        let keeps_photos = |row: isize| new.layout.has_row(row + shift, old.layout, row);
        let after = new.rows();
        let rows = first.row.min(after.start - shift)..(last.row + 1).max(after.end - shift);
        if rows.clone().all(keeps_photos) {
            if let Some(slide) = &mut self.0 {
                let rows = std::mem::take(&mut slide.rows).into_iter();
                slide.rows = rows.map(|(row, offset)| (row + shift, offset)).collect();
                slide.held += shift;
            }
            return;
        }

        let offsets = rows.map(|row| {
            let mut offset = self.offset(row, now);
            // A row that keeps its photos follows the edge at once. Any other
            // starts as it is, with its new first photo wherever that is now.
            if !keeps_photos(row) {
                let height = old.layout.row_height(row) + offset.height;
                let (from, to) = (old.layout.tiles(row).start, new.layout.tiles(row + shift));
                offset = Offset {
                    x: old.layout.row_x(row) + offset.x + new.layout.reach(from, to.start, height)
                        - new.layout.row_x(row + shift),
                    height: height - new.layout.row_height(row + shift),
                };
            }
            (row + shift, offset)
        });
        let offsets: BTreeMap<_, _> = offsets.collect();

        // The point at the top of the view stays where it is.
        let held = first.row + shift;
        let height = new.layout.row_height(held) + offsets[&held].height;
        let y = first.y.max(0.0) + first.y.min(0.0) * f64::from(height / first.height);
        self.0 = Some(Slide {
            rows: offsets,
            held,
            y: y - (new.layout.row_y(held) - new.scroll),
            progress: Animation::new(false)
                .duration(DURATION)
                .easing(Easing::EaseOutCubic)
                .go(true, now),
        });
    }

    /// The rows in view from the top down, stacked from the one that is held.
    fn strips(&self, view: View<'_>, now: Instant) -> Vec<Strip> {
        let (held, y) = match &self.0 {
            Some(slide) => (slide.held, slide.y * f64::from(slide.left(now))),
            None => (view.rows().start, 0.0),
        };
        let strip = |row: isize| {
            let offset = self.offset(row, now);
            Strip {
                row,
                x: view.layout.row_x(row) + offset.x,
                y: 0.0,
                height: view.layout.row_height(row) + offset.height,
            }
        };
        let gap = f64::from(GAP);
        let top = view.layout.row_y(held) - view.scroll + y;

        let mut strips = Vec::new();
        let mut y = top;
        let mut row = held;
        while y > gap {
            row -= 1;
            let above = strip(row);
            y -= f64::from(above.height) + gap;
            strips.push(Strip { y, ..above });
        }
        strips.reverse();
        let mut y = top;
        let mut row = held;
        while y < f64::from(view.height) {
            let below = strip(row);
            strips.push(Strip { y, ..below });
            y += f64::from(below.height) + gap;
            row += 1;
        }
        strips.retain(|strip| {
            strip.y < f64::from(view.height) && strip.y + f64::from(strip.height) > 0.0
        });
        strips
    }

    fn offset(&self, row: isize, now: Instant) -> Offset {
        let Some(slide) = &self.0 else {
            return Offset::default();
        };
        let left = slide.left(now);
        slide
            .rows
            .get(&row)
            .map_or(Offset::default(), |offset| Offset {
                x: offset.x * left,
                height: offset.height * left,
            })
    }
}

impl Slide {
    /// How much of the way is still to go, from 1 to 0.
    fn left(&self, now: Instant) -> f32 {
        self.progress.interpolate(1.0, 0.0, now)
    }
}

/// How far row numbers moved for the row at the top of the view. The view holds
/// that place still, so rows are matched by where they are on screen.
fn row_shift(old: View<'_>, new: View<'_>) -> isize {
    let row = old.rows().start;
    let middle = old.layout.row_y(row) + f64::from(old.layout.row_height(row)) / 2.0;
    let y = middle - old.scroll + new.scroll;
    new.layout.rows_between(y, y).start - row
}

#[cfg(test)]
mod tests {
    use super::super::layout::{Shape, Sizes};
    use super::*;

    const HEIGHT: f32 = 900.0;

    fn squares(count: usize) -> Sizes {
        (0..count).map(|_| Some((3000, 2000))).collect()
    }

    fn layout(sizes: &Sizes, width: f32) -> Layout {
        Layout::new(sizes.clone(), Shape::default(), width)
    }

    fn view(layout: &Layout, scroll: f64) -> View<'_> {
        View {
            layout,
            scroll,
            height: HEIGHT,
        }
    }

    fn find(tiles: &[Tile], index: usize) -> Vec<Tile> {
        let mut found: Vec<Tile> = tiles.iter().copied().filter(|t| t.index == index).collect();
        found.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
        found
    }

    fn close(a: Rectangle, b: Rectangle) -> bool {
        let sides = |of: Rectangle| [of.x, of.y, of.width, of.height];
        let pairs = sides(a).into_iter().zip(sides(b));
        pairs.map(|(a, b)| (a - b).abs()).all(|off| off < 0.5)
    }

    /// Widths where three and then four photos fit a row.
    const THREE: f32 = 930.0;
    const FOUR: f32 = 1200.0;

    #[test]
    fn tiles_follow_the_edge_while_rows_keep_their_photos() {
        let sizes = squares(30);
        let (old, new) = (layout(&sizes, THREE), layout(&sizes, THREE + 10.0));
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old, 0.0), view(&new, 0.0), now);
        assert!(!motion.is_animating(now));
        let tiles = motion.tiles(view(&new, 0.0), now);
        let last = find(&tiles, 2)[0].bounds;
        assert!((last.x + last.width - (THREE + 10.0)).abs() < 0.05);
    }

    #[test]
    fn a_photo_moving_to_the_next_row_wraps_around_the_sides() {
        let sizes = squares(30);
        let (old, new) = (layout(&sizes, FOUR), layout(&sizes, THREE));
        assert_eq!((old.tiles(0), new.tiles(0)), (0..4, 0..3));
        let start = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old, 0.0), view(&new, 0.0), start);

        let copies = find(&motion.tiles(view(&new, 0.0), start), 3);
        assert_eq!(copies.len(), 1);
        assert!(close(copies[0].bounds, view(&old, 0.0).rest(0, 3)));

        let halfway = start + DURATION / 2;
        let copies = find(&motion.tiles(view(&new, 0.0), halfway), 3);
        assert_eq!(copies.len(), 2);
        assert!(copies[0].bounds.x > view(&old, 0.0).rest(0, 3).x);
        assert!(copies[1].bounds.x < 0.0);

        let end = start + DURATION * 2;
        motion.drop_finished(end);
        assert!(!motion.is_animating(end));
        let copies = find(&motion.tiles(view(&new, 0.0), end), 3);
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].bounds, view(&new, 0.0).rest(1, 3));
    }

    #[test]
    fn a_photo_moving_up_a_row_enters_from_the_right() {
        let sizes = squares(30);
        let (old, new) = (layout(&sizes, THREE), layout(&sizes, FOUR));
        let start = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old, 0.0), view(&new, 0.0), start);
        let copies = find(&motion.tiles(view(&new, 0.0), start), 3);
        assert_eq!(copies.len(), 2);
        assert!(copies[0].bounds.x >= THREE);
        assert!(close(copies[1].bounds, view(&old, 0.0).rest(1, 3)));
    }

    #[test]
    fn a_row_pushed_out_of_view_slides_out() {
        let sizes = squares(60);
        let (old, new) = (layout(&sizes, FOUR), layout(&sizes, THREE));
        // The rows get taller, so the bottom row in view no longer is.
        let bottom = 4;
        let height = (old.row_y(bottom) + new.row_y(bottom)) as f32 / 2.0;
        let view = |layout| View {
            layout,
            scroll: 0.0,
            height,
        };
        assert_eq!((view(&old).rows(), view(&new).rows()), (0..5, 0..4));
        let start = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old), view(&new), start);
        for photo in old.tiles(bottom) {
            let was = view(&old).rest(bottom, photo);
            let copies = find(&motion.tiles(view(&new), start), photo);
            assert!(copies.iter().any(|copy| close(copy.bounds, was)), "{photo}");
        }
        let photo = old.tiles(bottom).start;
        let was = view(&old).rest(bottom, photo);
        let later = find(&motion.tiles(view(&new), start + DURATION / 10), photo);
        assert!(later.iter().any(|copy| copy.bounds.y > was.y));
    }

    #[test]
    fn a_big_jump_starts_from_what_was_there() {
        let sizes = squares(60);
        let widths = [2400.0, 620.0, FOUR, 1500.0];
        let layouts = widths.map(|width| layout(&sizes, width));
        let mut now = Instant::now();
        let mut motion = Motion::default();
        for pair in layouts.windows(2) {
            let (old, new) = (view(&pair[0], 0.0), view(&pair[1], 0.0));
            now += DURATION / 3;
            let before = motion.tiles(old, now);
            motion.carry(old, new, now);
            let after = motion.tiles(new, now);
            assert!(motion.is_animating(now));
            for tile in before
                .iter()
                .filter(|tile| tile.bounds.x < new.layout.width())
            {
                let same =
                    |other: &Tile| other.index == tile.index && close(other.bounds, tile.bounds);
                assert!(after.iter().any(same), "{tile:?} moved");
            }
        }
        let end = now + DURATION * 2;
        motion.drop_finished(end);
        let last = view(&layouts[3], 0.0);
        for tile in motion.tiles(last, end) {
            assert_eq!(
                tile.bounds,
                last.rest(last.layout.row_of(tile.index), tile.index)
            );
        }
    }

    #[test]
    fn a_size_that_arrives_slides_its_row_into_shape() {
        let known = squares(6);
        let mut sizes = known.to_vec();
        sizes[1] = Some((2000, 2400));
        let (old, new) = (layout(&known, FOUR), layout(&sizes.into(), FOUR));
        let start = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old, 0.0), view(&new, 0.0), start);
        assert!(motion.is_animating(start));
        let shown = motion.tiles(view(&new, 0.0), start);
        assert!(close(shown[0].bounds, view(&old, 0.0).rest(0, 0)));
        assert!(shown[1].bounds.height == shown[0].bounds.height);
    }

    #[test]
    fn rows_breaking_far_above_leave_the_view_alone() {
        // One wide photo at the top takes a row of its own only when narrow.
        let mut sizes: Vec<_> = vec![Some((3000, 2000)); 300];
        sizes[0] = Some((9000, 1000));
        let sizes: Sizes = sizes.into();
        let (old, new) = (layout(&sizes, THREE), layout(&sizes, THREE + 4.0));
        let tile = 200;
        let at = |layout: &Layout| layout.row_y(layout.row_of(tile));
        let (old_view, new_view) = (view(&old, at(&old)), view(&new, at(&new)));
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.carry(old_view, new_view, now);
        assert!(!motion.is_animating(now));
    }

    #[test]
    fn a_shorter_folder_does_not_break_the_move() {
        let (many, few) = (squares(200), squares(3));
        let (old, new) = (layout(&many, THREE), layout(&few, THREE));
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.carry(view(&old, 5000.0), view(&new, 0.0), now);
        assert!(!motion.tiles(view(&new, 0.0), now).is_empty());
        motion.carry(view(&new, 0.0), view(&old, 0.0), now);
        assert!(!motion.tiles(view(&old, 0.0), now).is_empty());
    }
}
