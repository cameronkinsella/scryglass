//! Justified rows: every photo keeps its shape and its row fills the width.
//! Row breaks are chosen together as a shortest path, so no row pays for the
//! ones before it.

use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use iced::{Rectangle, Size};

/// Space between tiles, and around the gallery.
pub const GAP: f32 = 6.0;

/// Width to height of a photo whose size is not known yet.
const UNKNOWN_RATIO: f32 = 1.5;

/// The average shape that gets exactly the wanted row height.
const NEUTRAL_RATIO: f32 = 1.5;

/// Row targets and heights as multiples of the wanted row height.
const SHORTEST_TARGET: f32 = 0.75;
const TALLEST_ROW: f32 = 2.0;

/// How far a row's height may drift from its target, as a multiple of it, before
/// a resize gives the row other photos.
const HOLD: RangeInclusive<f32> = 0.8..=1.25;

/// Row lengths always tried, however short the row gets.
const MIN_LOOKBACK: usize = 30;

/// Photo sizes in pixels, `None` until read. Replaced whole when any changes,
/// so comparing the pointer is enough to spot a change.
pub type Sizes = Arc<[Option<(u32, u32)>]>;

/// The settings that shape the rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub row_height: f32,
    /// How much taller rows of portrait photos get. 0 keeps every row alike.
    pub portrait_growth: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            row_height: 200.0,
            portrait_growth: 1.0,
        }
    }
}

impl Shape {
    fn tallest_target(self) -> f32 {
        NEUTRAL_RATIO.powf(self.portrait_growth).min(TALLEST_ROW)
    }

    /// The wanted height for a row whose photos average `ratio` wide to high.
    pub fn target(self, ratio: f32) -> f32 {
        let growth = (NEUTRAL_RATIO / ratio).powf(self.portrait_growth / 2.0);
        self.row_height * growth.clamp(SHORTEST_TARGET, self.tallest_target())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
    start: usize,
    /// Kept in `f64`, since a large folder is taller than `f32` can place to a
    /// fraction of a pixel.
    y: f64,
    height: f32,
    /// Photos came or went since it was laid out.
    changed: bool,
}

/// Where every photo goes at one width.
#[derive(Debug, Clone)]
pub struct Layout {
    sizes: Sizes,
    rows: Vec<Row>,
    width: f32,
    height: f64,
    pin: usize,
}

impl Layout {
    pub fn new(sizes: Sizes, shape: Shape, width: f32) -> Self {
        Self::pinned(sizes, shape, width, 0, None)
    }

    /// Lay out with `pin` starting a row, so rows breaking differently above it
    /// don't move the breaks below. The pinned photo joins the row above when that
    /// row can't fill the width without it, and the next photo is pinned instead.
    /// Rows of `held` keep their photos while their height allows it.
    pub fn pinned(
        sizes: Sizes,
        shape: Shape,
        width: f32,
        pin: usize,
        held: Option<&Layout>,
    ) -> Self {
        let width = width.max(1.0);
        let ratios: Vec<f32> = sizes.iter().map(|size| ratio(*size)).collect();
        let mut rows = Vec::new();
        let mut y = 0.0;
        let (breaks, pin) = breaks(&ratios, shape, width, pin, held);
        for (start, height) in breaks {
            rows.push(Row {
                start,
                y,
                height,
                changed: false,
            });
            y += f64::from(height) + f64::from(GAP);
        }
        Self {
            sizes,
            rows,
            width,
            height: (y - f64::from(GAP)).max(0.0),
            pin,
        }
    }

    /// The same rows for a changed list of `count` photos, still in the same order.
    /// `places` says where each photo is in it, if it's there.
    pub fn renumbered(&self, places: &[Option<usize>], count: usize) -> Self {
        let mut sizes = vec![None; count];
        // Where each photo is now, or the next one if it's gone.
        let mut starts = vec![count; places.len() + 1];
        for (tile, place) in places.iter().enumerate().rev() {
            starts[tile] = place.unwrap_or(starts[tile + 1]);
            if let Some(place) = place {
                sizes[*place] = self.sizes[tile];
            }
        }
        let rows = (0..self.row_count()).map(|index| {
            let (row, tiles) = (self.row(index), self.tiles(index));
            let (start, end) = (starts[tiles.start], starts[tiles.end]);
            let is_same = end - start == tiles.len() && places[tiles].iter().all(Option::is_some);
            Row {
                start,
                changed: row.changed || !is_same,
                ..row
            }
        });
        Self {
            sizes: sizes.into(),
            rows: rows.collect(),
            pin: starts[self.pin],
            ..*self
        }
    }

    /// The photo that was made to start a row.
    pub fn pin(&self) -> usize {
        self.pin
    }

    /// Whether this is already the layout of `sizes` at `width`.
    pub fn is_for(&self, sizes: &Sizes, width: f32) -> bool {
        Arc::ptr_eq(&self.sizes, sizes) && self.width == width.max(1.0)
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f64 {
        self.height
    }

    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    pub fn row_count(&self) -> isize {
        self.rows.len() as isize
    }

    /// Rows go on past both ends as empty ones, where photos wrap to and from when
    /// the number of rows changes.
    fn row(&self, row: isize) -> Row {
        let last = self.row_count() - 1;
        let nearest = row.clamp(0, last.max(0));
        let Some(edge) = self.rows.get(nearest as usize).copied() else {
            return Row {
                start: 0,
                y: 0.0,
                height: 0.0,
                changed: false,
            };
        };
        let beyond = row - nearest;
        Row {
            start: if beyond > 0 { self.len() } else { edge.start },
            y: edge.y + beyond as f64 * (f64::from(edge.height) + f64::from(GAP)),
            height: edge.height,
            changed: beyond == 0 && edge.changed,
        }
    }

    /// The photos in `row`.
    pub fn tiles(&self, row: isize) -> Range<usize> {
        self.row(row).start..self.row(row + 1).start
    }

    pub fn row_y(&self, row: isize) -> f64 {
        self.row(row).y
    }

    pub fn row_height(&self, row: isize) -> f32 {
        self.row(row).height
    }

    pub fn row_of(&self, tile: usize) -> isize {
        let next = self.rows.partition_point(|row| row.start <= tile);
        next.saturating_sub(1) as isize
    }

    /// The rows that touch the band from `top` to `bottom`.
    pub fn rows_between(&self, top: f64, bottom: f64) -> Range<isize> {
        let first = self
            .rows
            .partition_point(|row| row.y + f64::from(row.height) <= top);
        let end = self.rows.partition_point(|row| row.y < bottom);
        first as isize..end.max(first) as isize
    }

    /// The photo at a point, `None` between photos and past the last one.
    pub fn tile_at(&self, x: f32, y: f64) -> Option<usize> {
        let row = self.rows_between(y, y).start;
        if row >= self.row_count() || y < self.row_y(row) {
            return None;
        }
        self.tiles(row).find(|tile| {
            let (left, width) = self.span(row, *tile);
            (left..left + width).contains(&x)
        })
    }

    /// Where the first photo of `row` rests. The rows above the start come before
    /// every photo, so all of them are past the right side.
    pub fn row_x(&self, row: isize) -> f32 {
        if row < 0 { self.width + GAP } else { 0.0 }
    }

    /// Where `tile` rests along `row`, as its left edge and width.
    pub fn span(&self, row: isize, tile: usize) -> (f32, f32) {
        let height = self.row_height(row);
        let x = self.row_x(row) + self.reach(self.tiles(row).start, tile, height);
        (x, ratio(self.sizes[tile]) * height)
    }

    /// The photo of `row` whose middle is nearest to `x`.
    pub fn nearest(&self, row: isize, x: f32) -> Option<usize> {
        let off = |tile: usize| {
            let (left, width) = self.span(row, tile);
            (left + width / 2.0 - x).abs()
        };
        self.tiles(row).min_by(|a, b| off(*a).total_cmp(&off(*b)))
    }

    /// How far the left edge of `to` is from that of `from` in a strip this high.
    pub fn reach(&self, from: usize, to: usize, height: f32) -> f32 {
        let run = |tiles: Range<usize>| -> f32 {
            let widths = self.sizes[tiles]
                .iter()
                .map(|size| ratio(*size) * height + GAP);
            widths.sum()
        };
        if to < from {
            -run(to..from)
        } else {
            run(from..to)
        }
    }

    /// The photos of a strip that are in view, with their left edge and width. The
    /// first photo of `row` is at `x`, and the others go on from it both ways.
    pub fn strip(&self, row: isize, x: f32, height: f32) -> Vec<(usize, f32, f32)> {
        let width = |tile: usize| ratio(self.sizes[tile]) * height;
        let start = self.tiles(row).start;
        let mut tiles = Vec::new();
        let mut left = x;
        for tile in (0..start).rev() {
            if left <= 0.0 {
                break;
            }
            left -= width(tile) + GAP;
            tiles.push((tile, left, width(tile)));
        }
        tiles.reverse();
        let mut left = x;
        for tile in start..self.len() {
            if left >= self.width + GAP {
                break;
            }
            tiles.push((tile, left, width(tile)));
            left += width(tile) + GAP;
        }
        // It may start far to one side.
        tiles.retain(|(_, left, width)| *left < self.width + GAP && left + width > -GAP);
        tiles
    }

    /// Whether `row` has the same photos, of the same sizes, as a row of `other`.
    pub fn has_row(&self, row: isize, other: &Self, other_row: isize) -> bool {
        let tiles = self.tiles(row);
        tiles == other.tiles(other_row)
            && !other.row(other_row).changed
            && self.sizes[tiles.clone()] == other.sizes[tiles]
    }

    /// The photo itself inside a tile of `cell`: all of it, or its full size
    /// centered when the tile is larger than the photo.
    pub fn photo(&self, tile: usize, cell: Rectangle) -> Rectangle {
        let Some((w, h)) = self.sizes[tile] else {
            return cell;
        };
        let (w, h) = (w as f32, h as f32);
        if w >= cell.width && h >= cell.height {
            return cell;
        }
        Rectangle::new(
            iced::Point::new(cell.center_x() - w / 2.0, cell.center_y() - h / 2.0),
            Size::new(w, h),
        )
    }
}

fn ratio(size: Option<(u32, u32)>) -> f32 {
    match size {
        Some((w, h)) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => UNKNOWN_RATIO,
    }
}

/// The first photo and height of each row, minimizing how far rows miss their
/// target height, weighted by the photos in them. Also the photo made to start a
/// row: `pin`, or a later one when the row before it needs more photos to fill.
fn breaks(
    ratios: &[f32],
    shape: Shape,
    width: f32,
    mut pin: usize,
    held: Option<&Layout>,
) -> (Vec<(usize, f32)>, usize) {
    let count = ratios.len();
    let shortest = shape.row_height * SHORTEST_TARGET;
    let tallest = shape.row_height * shape.tallest_target();
    let limit = shape.row_height * TALLEST_ROW;
    // By the photo that follows it, the first photo of each row to hold.
    let mut held_starts = vec![None; count + 1];
    if let Some(held) = held.filter(|held| held.len() == count) {
        for row in 0..held.row_count() {
            let tiles = held.tiles(row);
            // A row can have lost all its photos.
            if !tiles.is_empty() {
                held_starts[tiles.end] = Some(tiles.start);
            }
        }
    }
    // The cheapest way to lay out the first n photos, and its last row.
    let mut costs = vec![0.0_f64; count + 1];
    let mut last_rows = vec![(0, 0.0); count + 1];

    for end in 1..=count {
        let mut best = f64::INFINITY;
        let mut fills = true;
        let mut total = 0.0;
        let first = if end > pin { pin } else { 0 };
        for start in (first..end).rev() {
            total += ratios[start];
            let tiles = end - start;
            let room = width - GAP * (tiles - 1) as f32;
            let height = room / total;
            let too_short = tiles > MIN_LOOKBACK && height < shortest / 2.0;
            if tiles > 1 && (room <= 0.0 || too_short) {
                break;
            }
            let cost = |miss: f32| costs[start] + tiles as f64 * f64::from(miss).powi(2);

            if held_starts[end] == Some(start) {
                let target = shape.target(total / tiles as f32);
                if HOLD.contains(&(height / target)) && costs[start] <= best {
                    best = costs[start];
                    let height = if end == count {
                        height.min(target)
                    } else {
                        height
                    };
                    last_rows[end] = (start, height);
                    fills = true;
                    continue;
                }
            }

            // No target is outside these bounds, so most rows are ruled out
            // without working theirs out.
            let ends_early = end == count && height > shortest;
            let at_least = (height - tallest).max(shortest - height).max(0.0);
            if !ends_early && cost(at_least) > best {
                continue;
            }
            let target = shape.target(total / tiles as f32);
            let (cost, height) = if end == count && height > target {
                (cost(0.0), target)
            } else {
                (cost(height - target), height)
            };
            if cost <= best {
                best = cost;
                last_rows[end] = (start, height.min(limit));
                fills = height <= limit;
            }
        }
        costs[end] = best;
        if end == pin && !fills {
            pin += 1;
        }
    }
    // Every photo from the pin on may have joined the last row.
    let pin = pin.min(last_rows[count].0);

    let mut rows = Vec::new();
    let mut end = count;
    while end > 0 {
        rows.push(last_rows[end]);
        end = last_rows[end].0;
    }
    rows.reverse();
    (rows, pin)
}

#[cfg(test)]
pub mod tests {
    #[test]
    fn rows_go_on_past_both_ends_without_photos() {
        let layout = folder(1000.0, 200.0);
        let count = layout.row_count();
        for row in -3..count + 3 {
            let below = layout.row_y(row) + f64::from(layout.row_height(row) + GAP);
            assert!((layout.row_y(row + 1) - below).abs() < 1e-3, "row {row}");
            assert_eq!(layout.tiles(row).is_empty(), !(0..count).contains(&row));
        }
        // Below the end everything is to the left, above the start to the right.
        let (x, width) = layout.span(count, FOLDER.len() - 1);
        assert!(x + width < 0.0);
        assert!(layout.span(-1, 0).0 > layout.width());
    }

    #[test]
    fn a_point_finds_the_photo_it_is_on() {
        let sizes: Sizes = vec![Some((3000, 2000)); 30].into();
        let layout = Layout::new(sizes, Shape::default(), 1000.0);
        for row in 0..layout.row_count() {
            let middle = layout.row_y(row) + f64::from(layout.row_height(row)) / 2.0;
            for tile in layout.tiles(row) {
                let (x, width) = layout.span(row, tile);
                assert_eq!(layout.tile_at(x + width / 2.0, middle), Some(tile));
            }
        }
        let gap = layout.row_y(1) - 1.0;
        assert_eq!(layout.tile_at(10.0, gap), None);
        assert_eq!(layout.tile_at(-1.0, 10.0), None);
        assert_eq!(layout.tile_at(10.0, layout.height() + 1.0), None);
    }

    use super::*;

    /// A real folder's mix of photo sizes.
    pub const FOLDER: [(u32, u32); 55] = [
        (3839, 4735),
        (3911, 4937),
        (3911, 4937),
        (3911, 4937),
        (3911, 4937),
        (1280, 960),
        (4067, 6263),
        (1280, 960),
        (1280, 960),
        (1280, 960),
        (1280, 960),
        (1280, 960),
        (3400, 2200),
        (3840, 2400),
        (3840, 2400),
        (3840, 2400),
        (3840, 2400),
        (3701, 3000),
        (3701, 3000),
        (3701, 3000),
        (2048, 1152),
        (2048, 1152),
        (2048, 1152),
        (2048, 1152),
        (2048, 1152),
        (5101, 5182),
        (950, 720),
        (5333, 3000),
        (5333, 3000),
        (5333, 3000),
        (5333, 3000),
        (5333, 3000),
        (5333, 3000),
        (2056, 3341),
        (1764, 2712),
        (2120, 3265),
        (2124, 2649),
        (3504, 2816),
        (3306, 3220),
        (1948, 3508),
        (2183, 2679),
        (2792, 2832),
        (2791, 4145),
        (2449, 3049),
        (2136, 1471),
        (3315, 4314),
        (4664, 4680),
        (3315, 4314),
        (5345, 4297),
        (5345, 4297),
        (2298, 2851),
        (5345, 4297),
        (2278, 2379),
        (5345, 4297),
        (12556, 11743),
    ];

    fn sizes(of: impl IntoIterator<Item = (u32, u32)>) -> Sizes {
        of.into_iter().map(Some).collect()
    }

    fn folder(width: f32, row_height: f32) -> Layout {
        let shape = Shape {
            row_height,
            ..Shape::default()
        };
        Layout::new(sizes(FOLDER), shape, width)
    }

    fn row_lengths(layout: &Layout) -> Vec<usize> {
        (0..layout.row_count())
            .map(|row| layout.tiles(row).len())
            .collect()
    }

    #[test]
    fn rows_match_the_approved_look() {
        let cases: [(f32, f32, &[usize], f64); 6] = [
            (
                480.0,
                200.0,
                &[
                    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
                    2, 1,
                ],
                6124.828,
            ),
            (
                800.0,
                200.0,
                &[4, 3, 3, 3, 3, 3, 3, 2, 3, 3, 3, 4, 3, 4, 3, 3, 3, 2],
                4031.702,
            ),
            (
                1280.0,
                200.0,
                &[6, 5, 4, 4, 4, 4, 4, 5, 5, 5, 5, 4],
                2785.882,
            ),
            (2560.0, 200.0, &[10, 8, 8, 8, 11, 10], 1397.726),
            (1280.0, 100.0, &[10, 8, 8, 8, 11, 10], 701.020),
            (
                1280.0,
                400.0,
                &[
                    3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 2, 3, 2,
                ],
                10414.614,
            ),
        ];
        for (width, row_height, rows, height) in cases {
            let layout = folder(width, row_height);
            assert_eq!(row_lengths(&layout), rows, "{width} wide");
            let off = (layout.height() - height).abs();
            assert!(off < 0.05, "{width} wide: {} high", layout.height());
        }
    }

    #[test]
    fn full_rows_reach_both_edges_and_keep_every_shape() {
        for width in [480.0, 733.0, 1280.0, 2560.0] {
            let layout = folder(width, 200.0);
            for row in 0..layout.row_count() - 1 {
                let tiles = layout.tiles(row);
                let (left, _) = layout.span(row, tiles.start);
                let (x, w) = layout.span(row, tiles.end - 1);
                assert_eq!(left, 0.0);
                assert!((x + w - width).abs() < 0.05, "row {row} at {width}");
                for tile in tiles {
                    let shape = layout.span(row, tile).1 / layout.row_height(row);
                    let (w, h) = FOLDER[tile];
                    assert!((shape - w as f32 / h as f32).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn portrait_growth_stays_within_its_limits() {
        let shape = |portrait_growth| Shape {
            row_height: 200.0,
            portrait_growth,
        };
        assert_eq!(shape(0.0).target(0.3), 200.0);
        assert_eq!(shape(0.0).target(6.0), 200.0);
        assert!((shape(1.0).target(1.5) - 200.0).abs() < 1e-3);
        assert!((shape(1.0).target(0.1) - 300.0).abs() < 1e-3);
        assert_eq!(shape(1.0).target(9.0), 150.0);
        assert_eq!(shape(2.0).target(0.1), 400.0);
    }

    /// Two portraits that would have to be taller than allowed to fill a row,
    /// then a panorama that would make them tiny.
    fn short_first_row() -> (Vec<(u32, u32)>, Shape) {
        let shape = Shape {
            row_height: 200.0,
            portrait_growth: 2.0,
        };
        (vec![(700, 1000), (700, 1000), (900_000, 1000)], shape)
    }

    #[test]
    fn no_row_is_taller_than_twice_the_wanted_height() {
        let (mut mixed, shape) = short_first_row();
        mixed.push((700, 1000));
        let layout = Layout::new(sizes(mixed), shape, 700.0);
        assert_eq!((layout.tiles(0), layout.row_height(0)), (0..2, 400.0));
        for row in 0..layout.row_count() {
            assert!(layout.row_height(row) <= 400.0);
        }
    }

    #[test]
    fn a_wide_window_fills_rows_of_many_narrow_photos() {
        let shape = Shape {
            row_height: 100.0,
            portrait_growth: 0.0,
        };
        let layout = Layout::new(sizes([(500, 1000); 400]), shape, 5120.0);
        for row in 0..layout.row_count() - 1 {
            let last = layout.tiles(row).end - 1;
            let (x, w) = layout.span(row, last);
            assert!((x + w - 5120.0).abs() < 0.5, "row {row} ends at {}", x + w);
        }
    }

    #[test]
    fn unknown_and_broken_sizes_hold_a_three_by_two_place() {
        let layout = Layout::new(
            Arc::from([None, Some((0, 50)), Some((3000, 2000))]),
            Shape::default(),
            5000.0,
        );
        let width = |tile| layout.span(0, tile).1;
        assert_eq!(width(0), width(2));
        assert_eq!(width(1), width(2));
    }

    #[test]
    fn an_empty_folder_and_one_photo_lay_out() {
        let empty = Layout::new(sizes([]), Shape::default(), 800.0);
        assert_eq!((empty.row_count(), empty.height()), (0, 0.0));
        assert_eq!(empty.rows_between(0.0, 600.0), 0..0);
        let one = Layout::new(sizes([(3000, 2000)]), Shape::default(), 800.0);
        assert_eq!(one.row_count(), 1);
        assert_eq!(one.row_height(0), 200.0);
    }

    #[test]
    fn rows_between_finds_only_the_rows_in_view() {
        let layout = folder(1280.0, 200.0);
        let (top, bottom) = (700.0, 1300.0);
        let found = layout.rows_between(top, bottom);
        for row in 0..layout.row_count() {
            let y = layout.row_y(row);
            let touches = y + f64::from(layout.row_height(row)) > top && y < bottom;
            assert_eq!(found.contains(&row), touches, "row {row}");
        }
        assert!(layout.rows_between(1e9, 1e9 + 600.0).is_empty());
    }

    #[test]
    fn a_photo_from_the_next_row_continues_past_the_edge() {
        let layout = folder(1280.0, 200.0);
        let next = layout.tiles(1).start;
        assert!((layout.span(0, next).0 - (1280.0 + GAP)).abs() < 0.05);
        let (x, w) = layout.span(1, next - 1);
        assert!((x + w + GAP).abs() < 0.05);
    }

    #[test]
    fn a_small_photo_is_never_enlarged() {
        let layout = Layout::new(sizes([(40, 20), (4000, 2000)]), Shape::default(), 900.0);
        let cell = Rectangle::new(iced::Point::new(10.0, 10.0), Size::new(400.0, 200.0));
        let small = layout.photo(0, cell);
        assert_eq!(small.size(), Size::new(40.0, 20.0));
        assert_eq!(small.center(), cell.center());
        assert_eq!(layout.photo(1, cell), cell);
    }

    /// `count` photos of the folder's sizes, shuffled the same way every time.
    fn shuffled(count: usize) -> Sizes {
        mixed(&FOLDER, count)
    }

    pub fn mixed(from: &[(u32, u32)], count: usize) -> Sizes {
        sizes((0..count).map(|index| {
            let mixed = (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            from[(mixed >> 32) as usize % from.len()]
        }))
    }

    #[test]
    fn a_pinned_photo_starts_a_row_at_every_width() {
        let sizes = shuffled(600);
        for pin in [1, 37, 300, 599] {
            for width in [480.0, 811.0, 1280.0, 2560.0] {
                let layout = Layout::pinned(sizes.clone(), Shape::default(), width, pin, None);
                assert!(layout.pin() >= pin);
                assert_eq!(
                    layout.tiles(layout.row_of(layout.pin())).start,
                    layout.pin()
                );
                let placed: Vec<usize> = (0..layout.row_count())
                    .flat_map(|row| layout.tiles(row))
                    .collect();
                assert_eq!(placed, (0..600).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn rows_above_the_pin_fill_the_width() {
        let sizes = shuffled(600);
        for pin in 290..310 {
            for width in [480.0, 811.0, 1280.0, 2560.0] {
                let layout = Layout::pinned(sizes.clone(), Shape::default(), width, pin, None);
                for row in 0..layout.row_of(layout.pin()) {
                    let (x, w) = layout.span(row, layout.tiles(row).end - 1);
                    assert!(
                        (x + w - width).abs() < 0.05,
                        "row {row}, pin {pin}, {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn pinning_the_start_of_a_row_changes_nothing_at_that_width() {
        for width in [480.0, 1280.0, 2560.0] {
            let layout = Layout::new(shuffled(600), Shape::default(), width);
            for row in [0, layout.row_count() / 2, layout.row_count() - 1] {
                let pin = layout.tiles(row).start;
                let pinned = Layout::pinned(shuffled(600), Shape::default(), width, pin, None);
                assert_eq!(pinned.rows, layout.rows, "row {row} at {width}");
            }
        }
    }

    #[test]
    fn rows_below_the_pin_ignore_the_photos_above_it() {
        let all = shuffled(600);
        let below: Sizes = all[200..].into();
        for width in [733.0, 1280.0] {
            let pinned = Layout::pinned(all.clone(), Shape::default(), width, 200, None);
            let alone = Layout::new(below.clone(), Shape::default(), width);
            let first = pinned.row_of(200);
            let lengths = row_lengths(&pinned);
            assert_eq!(lengths[first as usize..], row_lengths(&alone));
        }
    }

    #[test]
    fn a_row_that_lost_its_photos_leaves_the_others_held() {
        let shape = Shape::default();
        let before = shuffled(60);
        let mut rearranged = 0;
        for width in (700..1400).step_by(20) {
            let old = Layout::new(before.clone(), shape, width as f32);
            let width = width as f32 * 1.1;
            for row in 0..old.row_count() {
                let gone = old.tiles(row);
                let after = [&before[..gone.start], &before[gone.end..]].concat();
                let place = |tile| match tile {
                    tile if gone.contains(&tile) => None,
                    tile if tile < gone.start => Some(tile),
                    tile => Some(tile - gone.len()),
                };
                let places: Vec<_> = (0..before.len()).map(place).collect();
                let held = old.renumbered(&places, after.len());
                assert!(held.tiles(row).is_empty());

                let rows = (0..held.row_count()).map(|row| held.tiles(row));
                let rows: Vec<_> = rows.filter(|tiles| !tiles.is_empty()).collect();
                let can_stay = rows.iter().all(|tiles| {
                    let total: f32 = after[tiles.clone()].iter().map(|size| ratio(*size)).sum();
                    let height = (width - GAP * (tiles.len() - 1) as f32) / total;
                    HOLD.contains(&(height / shape.target(total / tiles.len() as f32)))
                });
                if can_stay {
                    let new = |held| Layout::pinned(after.clone().into(), shape, width, 0, held);
                    let kept: Vec<_> = rows.iter().map(|tiles| tiles.start).collect();
                    assert_eq!(starts(&new(Some(&held))), kept, "row {row}, {width} wide");
                    rearranged += usize::from(starts(&new(None)) != kept);
                }
            }
        }
        assert!(rearranged > 0, "they would have stayed anyway");
    }

    #[test]
    fn a_held_row_keeps_its_photos_until_its_height_is_out_of_range() {
        let sizes = shuffled(600);
        let pin = 300;
        let mut layout = Layout::pinned(sizes.clone(), Shape::default(), 900.0, pin, None);
        for step in 1..=300 {
            let width = 900.0 + 3.0 * step as f32;
            let next = Layout::pinned(sizes.clone(), Shape::default(), width, pin, Some(&layout));
            let in_range = (layout.row_of(pin)..layout.row_count()).all(|row| {
                let tiles = layout.tiles(row);
                let total: f32 = tiles.clone().map(|tile| ratio(sizes[tile])).sum();
                let height = (width - GAP * (tiles.len() - 1) as f32) / total;
                let target = Shape::default().target(total / tiles.len() as f32);
                HOLD.contains(&(height / target))
            });
            if in_range {
                assert_eq!(
                    row_lengths(&next)[next.row_of(pin) as usize..],
                    row_lengths(&layout)[layout.row_of(pin) as usize..],
                    "{width} wide"
                );
            }
            let placed: Vec<usize> = (0..next.row_count())
                .flat_map(|row| next.tiles(row))
                .collect();
            assert_eq!(placed, (0..600).collect::<Vec<_>>());
            assert_eq!(next.tiles(next.row_of(pin)).start, pin);
            layout = next;
        }
    }

    pub const LANDSCAPES: [(u32, u32); 1] = [(3000, 2000)];
    pub const PORTRAITS: [(u32, u32); 3] = [(3000, 2000), (3000, 2000), (2000, 3000)];
    pub const PHONE: [(u32, u32); 5] = [(3, 4), (4, 3), (16, 9), (9, 16), (7, 2)];
    const DRAGS: [(f32, f32); 4] = [
        (500.0, 1500.0),
        (2300.0, 700.0),
        (900.0, 2300.0),
        (1500.0, 500.0),
    ];

    #[test]
    fn the_row_above_the_pin_fills_all_through_a_drag() {
        for (name, mix) in [
            ("folder", &FOLDER[..]),
            ("landscapes", &LANDSCAPES),
            ("portraits", &PORTRAITS),
            ("phone", &PHONE),
        ] {
            let sizes = mixed(mix, 400);
            for (from, to) in DRAGS {
                for above in [1, 3, 20] {
                    let mut layout = Layout::new(sizes.clone(), Shape::default(), from);
                    if above >= layout.row_count() {
                        continue;
                    }
                    let mut pin = layout.tiles(above).start;
                    let step = 10.0 * (to - from).signum();
                    for at in 1..=((to - from) / step) as usize {
                        let width = from + step * at as f32;
                        let next = Layout::pinned(
                            sizes.clone(),
                            Shape::default(),
                            width,
                            pin,
                            Some(&layout),
                        );
                        let case =
                            format!("{name}, {from} to {to}, {above} rows down, {width} wide");
                        assert_eq!(starts(&next), whole_rows(&next), "{case}");
                        assert!(next.pin() >= pin, "{case}");
                        assert!(starts(&next).contains(&next.pin()), "{case}");
                        let row = next.row_of(next.pin()) - 1;
                        if row >= 0 {
                            let (x, w) = next.span(row, next.tiles(row).end - 1);
                            assert!((x + w - width).abs() < 0.05, "short, {case}");
                        }
                        pin = next.pin();
                        layout = next;
                    }
                }
            }
        }
    }

    fn starts(layout: &Layout) -> Vec<usize> {
        (0..layout.row_count())
            .map(|row| layout.tiles(row).start)
            .collect()
    }

    /// Where rows have to start for every photo to be placed once and in order.
    fn whole_rows(layout: &Layout) -> Vec<usize> {
        let mut next = 0;
        let starts = (0..layout.row_count())
            .map(|row| std::mem::replace(&mut next, layout.tiles(row).end))
            .collect();
        assert_eq!(next, layout.len());
        starts
    }

    #[test]
    fn photos_join_the_row_above_the_pin_until_it_fills() {
        // At 200 px tall by default, a row of 3:2 photos fills up to 400 px.
        let sizes = mixed(&LANDSCAPES, 60);
        let pin = |width| {
            let old = Layout::pinned(sizes.clone(), Shape::default(), 500.0, 1, None);
            Layout::pinned(sizes.clone(), Shape::default(), width, 1, Some(&old)).pin()
        };
        assert_eq!(pin(599.0), 1);
        assert_eq!(pin(602.0), 2);
        assert_eq!(pin(1205.0), 2);
        assert_eq!(pin(1207.0), 3);
        assert_eq!(pin(2300.0), 4);
    }

    #[test]
    fn a_short_row_further_up_leaves_the_pin_alone() {
        let (mut mixed, shape) = short_first_row();
        mixed.resize(300, (3000, 2000));
        let sizes = sizes(mixed);
        let old = Layout::new(sizes.clone(), shape, 700.0);
        let pin = old.tiles(old.row_of(200)).start;
        for width in [715.0, 725.0] {
            let new = Layout::pinned(sizes.clone(), shape, width, pin, Some(&old));
            let (x, w) = new.span(0, new.tiles(0).end - 1);
            assert!(x + w < width - 1.0, "the first row is short");
            assert_eq!(new.pin(), pin);
        }
    }

    #[test]
    fn a_folder_too_small_to_fill_a_row_becomes_one_row() {
        let sizes = mixed(&LANDSCAPES, 3);
        let old = Layout::pinned(sizes.clone(), Shape::default(), 500.0, 2, None);
        let new = Layout::pinned(sizes.clone(), Shape::default(), 2300.0, 2, Some(&old));
        assert_eq!((new.row_count(), new.pin()), (1, 0));
        assert_eq!(
            Layout::pinned(sizes_of_none(), Shape::default(), 900.0, 0, None).pin(),
            0
        );
    }

    fn sizes_of_none() -> Sizes {
        Arc::new([])
    }
}
