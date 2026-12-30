//! The gallery widget: lays the photos out for its own width and draws only the
//! rows in view, so scrolling and resizing need no app messages.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::layout::{Limits, Node};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::operation::{self, Operation, scrollable::AbsoluteOffset};
use iced::advanced::widget::{Id, Tree, tree};
use iced::advanced::{
    Clipboard, Layout as Placed, Renderer as _, Shell, Widget, mouse, overlay, text,
};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::scrollable::{self, Scrollbar};
use iced::{
    Border, Color, Element, Event, Font, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, touch, window,
};

use super::HOVER_DELAY;
use super::layout::{GAP, Layout, Shape, Sizes};
use super::motion::{Motion, Tile, View};
use crate::ui::gallery_surface::{Photo, Photos, Texture, pixels};
use crate::ui::{spinner, text_width};

/// Fits the scrollbar inside the gap beside the photos.
const SCROLLBAR_WIDTH: f32 = 4.0;
const SCROLLBAR_MARGIN: f32 = (GAP - SCROLLBAR_WIDTH) / 2.0;

const BADGE_TEXT: f32 = 11.0;
const BADGE_HEIGHT: f32 = 18.0;
const BADGE_PADDING: f32 = 5.0;
/// From the badge to the photo's corner.
const BADGE_MARGIN: f32 = 6.0;

const SPINNER_SIZE: f32 = 24.0;

/// How far a finger can move and still have tapped, in logical pixels.
/// <https://chromium.googlesource.com/android_tools/+/HEAD/sdk/sources/android-25/android/view/ViewConfiguration.java>
const TAP_SLOP: f32 = 8.0;

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub placeholder: Color,
    pub hovered: Border,
    /// Laid over the photo a menu is open on.
    pub marked: Color,
    /// Laid over the others meanwhile.
    pub dimmed: Color,
}

/// Marks a photo that can play.
#[derive(Debug, Clone, PartialEq)]
pub struct Badge {
    icon: Option<(String, Font, text::Shaping)>,
    label: String,
    label_width: f32,
}

impl Badge {
    pub fn animation() -> Self {
        Self::new(None, "GIF".into())
    }

    pub fn video(duration: Option<Duration>) -> Self {
        let icon = iced_fonts::bootstrap::advanced_text::play_fill();
        let label = duration
            .map(|duration| crate::components::video_controls::clock_label(duration.as_secs_f64()));
        Self::new(
            Some((icon.0, icon.1, text::Shaping::Advanced)),
            label.unwrap_or_default(),
        )
    }

    fn new(icon: Option<(String, Font, text::Shaping)>, label: String) -> Self {
        Self {
            icon,
            label_width: text_width(&label, BADGE_TEXT),
            label,
        }
    }

    fn width(&self) -> f32 {
        let icon = self.icon.as_ref().map_or(0.0, |_| BADGE_TEXT);
        let gap = if self.icon.is_some() && !self.label.is_empty() {
            BADGE_PADDING
        } else {
            0.0
        };
        icon + gap + self.label_width + 2.0 * BADGE_PADDING
    }

    /// Draw in the bottom left corner of `photo`, if it fits.
    fn draw(&self, renderer: &mut Renderer, photo: Rectangle, clip: Rectangle) {
        let size = Size::new(self.width(), BADGE_HEIGHT);
        if size.width + 2.0 * BADGE_MARGIN > photo.width
            || size.height + 2.0 * BADGE_MARGIN > photo.height
        {
            return;
        }
        let corner = Point::new(
            photo.x + BADGE_MARGIN,
            photo.y + photo.height - BADGE_MARGIN - size.height,
        );
        renderer.fill_quad(
            Quad {
                bounds: Rectangle::new(corner, size),
                border: iced::border::rounded(4.0),
                ..Quad::default()
            },
            Color::BLACK.scale_alpha(0.6),
        );
        let mut x = corner.x + BADGE_PADDING;
        let middle = corner.y + size.height / 2.0;
        let mut write = |content: &str, font, shaping, x| {
            text::Renderer::fill_text(
                renderer,
                text::Text {
                    content: content.to_owned(),
                    bounds: size,
                    size: BADGE_TEXT.into(),
                    line_height: text::LineHeight::default(),
                    font,
                    align_x: text::Alignment::Left,
                    align_y: alignment::Vertical::Center,
                    shaping,
                    wrapping: text::Wrapping::None,
                },
                Point::new(x, middle),
                Color::WHITE,
                clip,
            );
        };
        if let Some((icon, font, shaping)) = &self.icon {
            write(icon, *font, *shaping, x);
            x += BADGE_TEXT + BADGE_PADDING;
        }
        if !self.label.is_empty() {
            write(
                &self.label,
                crate::i18n::font(),
                text::Shaping::default(),
                x,
            );
        }
    }
}

/// A photo in view and the size it takes on screen in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Visible {
    pub index: usize,
    pub size: (u32, u32),
}

/// The best picture there is of a photo so far.
pub struct Shown {
    pub texture: Weak<dyn Texture>,
    /// Whether it is much larger than its tile and needs filtering down.
    pub shrink: bool,
}

/// What a gallery shows and what it tells the app.
pub struct Contents<'a, Message> {
    /// Replaced whole when any file changes, like the sizes.
    pub files: Arc<[PathBuf]>,
    pub sizes: Sizes,
    pub shape: Shape,
    /// The photo to open at.
    pub open_at: usize,
    /// The image being viewed, where the highlight starts.
    pub current: usize,
    /// Physical pixels to a logical one, until the window reports a change.
    pub scale: f32,
    pub picture: Box<dyn Fn(usize) -> Option<Shown> + 'a>,
    /// Whether a photo without a picture may still get one.
    pub loading: Box<dyn Fn(usize) -> bool + 'a>,
    pub badge: Box<dyn Fn(usize) -> Option<&'a Badge> + 'a>,
    /// Drawn in place of a photo.
    pub playing: Option<(usize, Element<'a, Message>)>,
    /// Off while something else in the window takes the clicks and keys.
    pub interactive: bool,
    /// The file an open menu or dialog is about.
    pub marked: Option<&'a Path>,
    pub style: fn(&Theme) -> Style,
    /// The photos in view, from the middle out, whenever others come into view
    /// or their size changes.
    pub on_view: Box<dyn Fn(Vec<Visible>, f32) -> Message + 'a>,
    /// The pointer has rested on a photo for a while, or no longer does.
    pub on_rest: Box<dyn Fn(Option<usize>) -> Message + 'a>,
    pub on_open: Box<dyn Fn(usize) -> Message + 'a>,
    pub on_open_beside: Box<dyn Fn(usize) -> Message + 'a>,
    /// Also on while a photo's menu is open, to move it to another photo.
    pub on_menu: Option<Box<dyn Fn(usize) -> Message + 'a>>,
    /// The wheel was turned over the photos.
    pub on_wheel: Option<Message>,
}

/// The photos a gallery of `area` would open with.
pub fn opening_view(sizes: Sizes, shape: Shape, open_at: usize, area: Size) -> Range<usize> {
    let layout = Layout::new(sizes, shape, area.width - 2.0 * GAP);
    let scroll = open_offset(&layout, open_at, area.height);
    let scroll = scroll.clamp(0.0, furthest(&layout, area.height));
    let top = scroll - f64::from(GAP);
    let rows = layout.rows_between(top, top + f64::from(area.height));
    layout.tiles(rows.start).start..layout.tiles(rows.end).start
}

pub fn gallery<'a, Message: 'a>(mut contents: Contents<'a, Message>) -> Element<'a, Message> {
    let (interactive, current) = (contents.interactive, contents.current);
    let on_wheel = contents.on_wheel.take();
    let tiles = Tiles(contents);
    let bar = Scrollbar::new()
        .width(SCROLLBAR_WIDTH)
        .scroller_width(SCROLLBAR_WIDTH)
        .margin(SCROLLBAR_MARGIN);
    Element::new(Gallery {
        content: scrollable::Scrollable::with_direction(
            Element::new(tiles),
            scrollable::Direction::Vertical(bar),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        interactive,
        current,
        on_wheel,
    })
}

/// The scrollable around the tiles. It holds the photos in view in place when
/// they are laid out again, before anything is drawn.
struct Gallery<'a, Message> {
    content: Element<'a, Message>,
    interactive: bool,
    current: usize,
    on_wheel: Option<Message>,
}

impl<Message> Widget<Message, Theme, Renderer> for Gallery<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let scrollable = &mut tree.children[0];
        let content = self.content.as_widget_mut();
        let node = content.layout(scrollable, renderer, limits);
        let state = scrollable.children[0].state.downcast_mut::<State>();
        if let Some(offset) = state.settle(node.size().height) {
            content.operate(
                scrollable,
                Placed::new(&node),
                renderer,
                &mut ScrollTo(offset),
            );
        }
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Placed<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Placed<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }))
            && cursor.is_over(layout.bounds())
            && let Some(message) = self.on_wheel.take()
        {
            shell.publish(message);
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        // Taken over at once, since sizes can arrive before the next event.
        let mut offset = Offset::default();
        let scrollable = &mut tree.children[0];
        let content = self.content.as_widget_mut();
        content.operate(scrollable, layout, renderer, &mut offset);
        let state = scrollable.children[0].state.downcast_mut::<State>();
        state.scrolled_to(offset.0, layout.bounds().height);
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modifiers,
            ..
        }) = event
            && self.interactive
            && modifiers.is_empty()
            && !shell.is_event_captured()
        {
            let Some(offset) = state.press(*key, self.current, layout.bounds().height) else {
                return;
            };
            self.content.as_widget_mut().operate(
                scrollable,
                layout,
                renderer,
                &mut ScrollTo(offset),
            );
            shell.capture_event();
            shell.request_redraw();
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Placed<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Placed<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Placed<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Scrolls the gallery's own scrollable, and none of its children.
struct ScrollTo(f32);

impl Operation for ScrollTo {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
        _translation: Vector,
        state: &mut dyn operation::Scrollable,
    ) {
        state.scroll_to(AbsoluteOffset {
            x: None,
            y: Some(self.0),
        });
    }
}

/// Reads how far the gallery's own scrollable is scrolled, in whole pixels.
#[derive(Default)]
struct Offset(f32);

impl Operation for Offset {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn operation::Scrollable,
    ) {
        self.0 = translation.y;
    }
}

struct Tiles<'a, Message>(Contents<'a, Message>);

/// The photo held in place at the start of its row, and where the view starts:
/// some way down that row, or in the gap above it, which is as high in every
/// layout.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Anchor {
    tile: usize,
    fraction: f64,
    gap: f64,
}

#[derive(Debug, Default)]
struct State {
    files: Arc<[PathBuf]>,
    layout: Option<Arc<Layout>>,
    shape: Shape,
    open_at: usize,
    /// Set by a new layout until the scroll offset matches it.
    unsettled: bool,
    /// How far down the view starts. The scrollable only knows whole pixels, so
    /// the photos are placed by this and not by `offset`.
    scroll: f64,
    /// Where the scrollable is for `scroll`.
    offset: f32,
    /// Kept until the user scrolls, so resizing back returns to the same place.
    anchor: Option<Anchor>,
    /// What the last frame showed, scrolled along with the user since.
    drawn: Option<(Arc<Layout>, f64)>,
    motion: Motion,
    now: Option<Instant>,
    /// Tiles on screen that are still loading with nothing to show, and since when.
    empty: HashMap<usize, Instant>,
    scale: f32,
    /// What the app was last told is in view.
    viewed: Option<(Vec<Visible>, f32)>,
    /// The photo under the pointer, and the offset it was scrolled to.
    hovered: Option<(usize, f64)>,
    /// When the pointer will have rested there, until the app is told.
    rests_at: Option<Instant>,
    /// Whether the app was told that it rests there.
    rested: bool,
    pressed: Option<usize>,
    /// The photo under a finger, and where the finger came down.
    touched: Option<(usize, Point)>,
    /// The photo the arrow keys are at.
    highlighted: Option<usize>,
}

impl State {
    /// Take in a changed file list, staying at the same file. The photos slide to
    /// their new places if they are still in the same order.
    fn follow(&mut self, files: &Arc<[PathBuf]>) {
        if Arc::ptr_eq(&self.files, files) {
            return;
        }
        let old = std::mem::replace(&mut self.files, files.clone());
        let places = places(&old, files);
        if let Some(anchor) = self.anchor() {
            let tile = nearest_place(&places, anchor.tile);
            self.anchor = Some(Anchor {
                tile: tile.unwrap_or(anchor.tile.min(files.len().saturating_sub(1))),
                ..anchor
            });
        }
        self.highlighted = self
            .highlighted
            .and_then(|tile| nearest_place(&places, tile));
        // The old numbers mean other files now.
        let (layout, drawn) = (self.layout.take(), self.drawn.take());
        if let Some(places) = in_order(places) {
            let renumbered =
                |layout: Arc<Layout>| Arc::new(layout.renumbered(&places, files.len()));
            self.layout = layout.map(renumbered);
            self.drawn = drawn.map(|(layout, scroll)| (renumbered(layout), scroll));
        } else {
            self.motion = Motion::default();
        }
        self.empty.clear();
        self.viewed = None;
        self.pressed = None;
        self.touched = None;
        // The app stopped what was playing, so the pointer has to rest again.
        self.hovered = None;
        self.rests_at = None;
        self.rested = false;
    }

    fn lay_out(&mut self, sizes: &Sizes, shape: Shape, width: f32) -> Arc<Layout> {
        // A minimized window has no width, and comes back to the rows it had.
        if let Some(layout) = &self.layout
            && (width <= 0.0 || layout.is_for(sizes, width) && self.shape == shape)
        {
            return layout.clone();
        }
        let pin = self.anchor().map_or(0, |anchor| anchor.tile);
        let held = self.layout.as_deref();
        let layout = Arc::new(Layout::pinned(sizes.clone(), shape, width, pin, held));
        if let Some(anchor) = &mut self.anchor {
            anchor.tile = layout.pin();
        }
        self.layout = Some(layout.clone());
        self.shape = shape;
        self.unsettled = true;
        layout
    }

    /// The photo to hold through a new layout, `None` before the first frame.
    fn anchor(&mut self) -> Option<Anchor> {
        if self.anchor.is_none() && self.drawn.is_some() {
            // Where the view is now. The user can have scrolled since the last frame.
            let layout = self.layout.as_deref();
            self.anchor = layout.map(|layout| Anchor::at(layout, self.scroll));
        }
        self.anchor
    }

    /// The scrollable's offset for a new layout, or `None` when nothing was laid
    /// out again.
    fn settle(&mut self, view_height: f32) -> Option<f32> {
        if !std::mem::take(&mut self.unsettled) {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let scroll = match self.anchor {
            None => open_offset(layout, self.open_at, view_height),
            Some(anchor) => anchor.offset(layout),
        };
        Some(self.place(scroll, view_height))
    }

    /// Start the view at `scroll`, or as near as it can. Returns the scrollable's
    /// offset for it.
    fn place(&mut self, scroll: f64, view_height: f32) -> f32 {
        let Some(layout) = &self.layout else {
            return self.offset;
        };
        self.scroll = scroll.clamp(0.0, furthest(layout, view_height));
        // As the scrollable rounds it, or the next event would look like the
        // user scrolled.
        let end = (content_height(layout) - view_height).max(0.0);
        self.offset = (self.scroll.round() as f32).min(end).round();
        self.offset
    }

    /// The scrollable's offset after a key, or `None` if it isn't one for the
    /// gallery. `current` is the image being viewed.
    fn press(&mut self, key: Named, current: usize, view_height: f32) -> Option<f32> {
        let layout = self.layout.clone()?;
        let scroll = match key {
            Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown => {
                let tile = self.highlight_after(key, &layout, current, view_height)?;
                self.highlighted = Some(tile);
                self.scroll_to_show(&layout, tile, view_height)
            }
            _ => self.scroll_for(key, &layout, view_height)?,
        };
        let scroll = scroll.clamp(0.0, furthest(&layout, view_height));
        let before = self.scroll;
        if scroll != before {
            self.scroll_to(scroll, view_height);
        }
        if let Some(tile) = self.highlighted {
            self.highlighted = match key {
                Named::Home => Some(0),
                Named::End => layout.len().checked_sub(1),
                Named::PageUp | Named::PageDown => self
                    .beside(&layout, tile, before, view_height)
                    .or(Some(tile)),
                _ => Some(tile),
            };
        }
        Some(self.offset)
    }

    /// The photo an arrow key goes to. The first one only shows the highlight, at
    /// the current image or else at the first photo in view.
    fn highlight_after(
        &self,
        key: Named,
        layout: &Layout,
        current: usize,
        view_height: f32,
    ) -> Option<usize> {
        let last = layout.len().checked_sub(1)?;
        let Some(tile) = self.highlighted.map(|tile| tile.min(last)) else {
            let current = current.min(last);
            let in_view = view(layout, self.scroll, view_height).rows();
            if in_view.contains(&layout.row_of(current)) {
                return Some(current);
            }
            let first = self.whole_rows(layout, view_height).start;
            return Some(layout.tiles(first).start);
        };
        let row = layout.row_of(tile);
        let (left, width) = layout.span(row, tile);
        let middle = left + width / 2.0;
        match key {
            Named::ArrowLeft => Some(tile.saturating_sub(1)),
            Named::ArrowRight => Some((tile + 1).min(last)),
            Named::ArrowUp if row > 0 => layout.nearest(row - 1, middle),
            Named::ArrowDown if row + 1 < layout.row_count() => layout.nearest(row + 1, middle),
            _ => Some(tile),
        }
    }

    /// The photo now where `tile` was on screen when the view started at `before`.
    fn beside(&self, layout: &Layout, tile: usize, before: f64, view_height: f32) -> Option<usize> {
        let middle = |row: isize| layout.row_y(row) + f64::from(layout.row_height(row)) / 2.0;
        let row = layout.row_of(tile);
        let (left, width) = layout.span(row, tile);
        let wanted = middle(row) - before + self.scroll;
        let off = |row: isize| (middle(row) - wanted).abs();
        let rows = self.whole_rows(layout, view_height);
        let row = rows.min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
        layout.nearest(row, left + width / 2.0)
    }

    /// The rows that are in view as a whole, or in part if none is.
    fn whole_rows(&self, layout: &Layout, view_height: f32) -> Range<isize> {
        let rows = view(layout, self.scroll, view_height).rows();
        // The view can start between two pixels.
        let is_whole = |row: &isize| {
            let top = layout.row_y(*row) + f64::from(GAP) - self.scroll;
            top > -1.0 && top + f64::from(layout.row_height(*row)) < f64::from(view_height) + 1.0
        };
        let first = rows.clone().find(is_whole);
        let last = rows.clone().rev().find(is_whole);
        first
            .zip(last)
            .map_or(rows, |(first, last)| first..last + 1)
    }

    /// Where the view starts after scrolling just enough to show `tile` and the
    /// gaps around it.
    fn scroll_to_show(&self, layout: &Layout, tile: usize, view_height: f32) -> f64 {
        let row = layout.row_of(tile);
        let top = layout.row_y(row);
        let height = f64::from(layout.row_height(row)) + 2.0 * f64::from(GAP);
        let lowest = top + height - f64::from(view_height);
        self.scroll.max(lowest).min(top)
    }

    /// Scroll for the user. What the last frame showed moves along, so a layout
    /// that changes before the next one is compared with the same place.
    fn scroll_to(&mut self, scroll: f64, view_height: f32) {
        let before = self.scroll;
        self.place(scroll, view_height);
        self.anchor = None;
        if let Some((_, drawn)) = &mut self.drawn {
            *drawn += self.scroll - before;
        }
    }

    fn scroll_for(&self, key: Named, layout: &Layout, view_height: f32) -> Option<f64> {
        match key {
            Named::PageDown => Some(self.scroll + f64::from(view_height)),
            Named::PageUp => Some(self.scroll - f64::from(view_height)),
            Named::Home => Some(0.0),
            Named::End => Some(furthest(layout, view_height)),
            _ => None,
        }
    }

    /// The photos in view in order, with their size on screen and how far they
    /// are from the middle.
    fn visible(&self, view_height: f32) -> Vec<(Visible, f32)> {
        let Some(layout) = &self.layout else {
            return Vec::new();
        };
        let view = view(layout, self.scroll, view_height);
        let middle = Point::new(layout.width() / 2.0, view_height / 2.0);
        view.rows()
            .flat_map(|row| layout.tiles(row).map(move |tile| (row, tile)))
            .map(|(row, index)| {
                let cell = view.rest(row, index);
                let visible = Visible {
                    index,
                    size: pixels(layout.photo(index, cell).size(), self.scale),
                };
                (visible, cell.center().distance(middle))
            })
            .collect()
    }

    /// What is in view, nearest the middle first, if the app doesn't know yet.
    fn news(&mut self, view_height: f32) -> Option<Vec<Visible>> {
        let mut tiles = self.visible(view_height);
        let viewed = (tiles.iter().map(|(tile, _)| *tile).collect(), self.scale);
        if self.viewed.as_ref() == Some(&viewed) {
            return None;
        }
        self.viewed = Some(viewed);
        tiles.sort_by(|a, b| a.1.total_cmp(&b.1));
        Some(tiles.into_iter().map(|(tile, _)| tile).collect())
    }

    /// Note which tiles on screen are still `empty`. Returns when their spinners
    /// need to be drawn again.
    fn wait(&mut self, empty: impl Fn(usize) -> bool, view_height: f32) -> Option<Instant> {
        let (layout, now) = (self.layout.as_ref()?, self.now?);
        let tiles = self
            .motion
            .tiles(view(layout, self.scroll, view_height), now);
        self.empty = tiles
            .iter()
            .filter(|tile| empty(tile.index))
            .map(|tile| {
                let since = self.empty.get(&tile.index);
                (tile.index, since.copied().unwrap_or(now))
            })
            .collect();
        let since = self.empty.values();
        since.map(|since| spinner::next_redraw(*since, now)).min()
    }

    /// Follow the scrollable when it is anywhere but where it was put.
    fn scrolled_to(&mut self, offset: f32, view_height: f32) {
        if offset != self.offset {
            self.scroll_to(f64::from(offset), view_height);
            self.offset = offset;
        }
    }

    /// Bring the motion up to the frame about to be drawn.
    fn advance(&mut self, view_height: f32, now: Instant) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        self.motion.drop_finished(now);
        if let Some((drawn, scroll)) = &self.drawn
            && !Arc::ptr_eq(drawn, &layout)
        {
            self.motion.carry(
                view(drawn, *scroll, view_height),
                view(&layout, self.scroll, view_height),
                now,
            );
        }
        self.drawn = Some((layout, self.scroll));
        self.now = Some(now);
    }
}

/// Where each file of `old` is in `new`. One with another in its place was
/// renamed, and counts as the same.
fn places(old: &[PathBuf], new: &[PathBuf]) -> Vec<Option<usize>> {
    let by_path: HashMap<&Path, usize> = new
        .iter()
        .enumerate()
        .map(|(place, path)| (path.as_path(), place))
        .collect();
    let places = old.iter().map(|path| by_path.get(path.as_path()).copied());
    let mut places: Vec<_> = places.collect();
    let mut gone = (0..old.len()).filter(|index| places[*index].is_none());
    if let (Some(index), None) = (gone.next(), gone.next())
        && old.len() == new.len()
        && !places.contains(&Some(index))
    {
        places[index] = Some(index);
    }
    places
}

/// Where the file at `index` is now. If it is gone, the nearest one after it
/// that isn't, or else before it.
fn nearest_place(places: &[Option<usize>], index: usize) -> Option<usize> {
    let (before, after) = places.split_at(index.min(places.len()));
    let mut found = after.iter().chain(before.iter().rev()).flatten();
    found.next().copied()
}

/// `places` without the one file that moved past others, as a renamed one does.
/// `None` if more of them are in another order, or none is left.
fn in_order(mut places: Vec<Option<usize>>) -> Option<Vec<Option<usize>>> {
    let is_ordered = |places: &[Option<usize>]| places.iter().flatten().is_sorted();
    if is_ordered(&places) {
        return places.iter().any(Option::is_some).then_some(places);
    }
    let left = (0..places.len()).filter(|index| places[*index].is_some());
    let left: Vec<usize> = left.collect();
    let swapped = left
        .windows(2)
        .find(|pair| places[pair[0]] > places[pair[1]])?;
    for index in swapped {
        let place = places[*index].take();
        if is_ordered(&places) {
            return Some(places);
        }
        places[*index] = place;
    }
    None
}

impl Anchor {
    /// The first photo in view.
    fn at(layout: &Layout, scroll: f64) -> Self {
        let top = scroll - f64::from(GAP);
        let row = layout.rows_between(top, f64::INFINITY).start;
        let below = top - layout.row_y(row);
        Self {
            tile: layout.tiles(row).start,
            fraction: below.max(0.0) / f64::from(layout.row_height(row).max(1.0)),
            gap: (-below).max(0.0),
        }
    }

    /// Where the view starts to show the photo in the same place.
    fn offset(self, layout: &Layout) -> f64 {
        let row = layout.row_of(self.tile);
        let below = self.fraction * f64::from(layout.row_height(row));
        layout.row_y(row) + below + f64::from(GAP) - self.gap
    }
}

fn content_height(layout: &Layout) -> f32 {
    layout.height() as f32 + 2.0 * GAP
}

/// The furthest down a view can start.
fn furthest(layout: &Layout, view_height: f32) -> f64 {
    (layout.height() + 2.0 * f64::from(GAP) - f64::from(view_height)).max(0.0)
}

/// The part of `layout` a scroll offset shows, without the gap around it.
fn view(layout: &Layout, scroll: f64, height: f32) -> View<'_> {
    View {
        layout,
        scroll: scroll - f64::from(GAP),
        height,
    }
}

/// Where the gallery opens: at the top if `tile` fits there, otherwise with its
/// row in the middle.
fn open_offset(layout: &Layout, tile: usize, view_height: f32) -> f64 {
    let gap = f64::from(GAP);
    let row = layout.row_of(tile);
    let top = layout.row_y(row) + gap;
    let height = f64::from(layout.row_height(row));
    let view_height = f64::from(view_height);
    if top + height + gap <= view_height {
        0.0
    } else {
        top - (view_height - height) / 2.0
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Tiles<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            files: self.0.files.clone(),
            open_at: self.0.open_at,
            scale: self.0.scale,
            ..State::default()
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let width = limits.max().width;
        let state = tree.state.downcast_mut::<State>();
        state.follow(&self.0.files);
        let layout = state.lay_out(&self.0.sizes, self.0.shape, width - 2.0 * GAP);
        Node::new(Size::new(width, content_height(&layout)))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Placed<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                state.advance(viewport.height, *now);
                if state.motion.is_animating(*now) {
                    shell.request_redraw();
                }
                let empty = |index| (self.0.loading)(index) && (self.0.picture)(index).is_none();
                if let Some(at) = state.wait(empty, viewport.height) {
                    shell.request_redraw_at(at);
                }
                if let Some(tiles) = state.news(viewport.height) {
                    shell.publish((self.0.on_view)(tiles, state.scale));
                }
            }
            Event::Window(window::Event::Rescaled(scale)) => state.scale = *scale,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Enter),
                modifiers,
                ..
            }) if self.0.interactive && modifiers.is_empty() => {
                if let Some(tile) = state.highlighted {
                    shell.publish((self.0.on_open)(tile));
                    shell.capture_event();
                }
                return;
            }
            Event::Mouse(_) | Event::Touch(_) => {}
            _ => return,
        }

        let pointed = cursor.position_over(*viewport).and_then(|at| {
            let at = at - viewport.position();
            state
                .layout
                .as_ref()?
                .tile_at(at.x - GAP, state.scroll + f64::from(at.y - GAP))
        });
        let under = pointed.filter(|_| self.0.interactive);
        if !self.0.interactive {
            state.pressed = None;
            state.touched = None;
        }
        let hovered = under.map(|tile| (tile, state.scroll));
        if state.hovered != hovered {
            state.hovered = hovered;
            state.rests_at = under.map(|_| Instant::now() + HOVER_DELAY);
            if std::mem::take(&mut state.rested) {
                shell.publish((self.0.on_rest)(None));
            }
            if matches!(event, Event::Mouse(_) | Event::Touch(_)) {
                shell.request_redraw();
            }
        }
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                if state.rests_at.take_if(|at| *at <= *now).is_some() {
                    state.rested = true;
                    shell.publish((self.0.on_rest)(under));
                } else if let Some(at) = state.rests_at {
                    shell.request_redraw_at(at);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.pressed = under;
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(tile) = state.pressed.take()
                    && under == Some(tile)
                {
                    shell.publish((self.0.on_open)(tile));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if let Some(tile) = under {
                    shell.publish((self.0.on_open_beside)(tile));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let (Some(tile), Some(on_menu)) = (pointed, &self.0.on_menu) {
                    shell.publish(on_menu(tile));
                    // Otherwise this also closes the menu that is open.
                    shell.capture_event();
                }
            }
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                state.touched = under.map(|tile| (tile, *position));
            }
            Event::Touch(touch::Event::FingerLifted { position, .. }) => {
                if let Some((tile, from)) = state.touched.take()
                    && under == Some(tile)
                    && position.distance(from) < TAP_SLOP
                {
                    shell.publish((self.0.on_open)(tile));
                }
            }
            Event::Touch(touch::Event::FingerLost { .. }) => state.touched = None,
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        _layout: Placed<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if state.hovered.is_some() && cursor.is_over(*viewport) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        _layout: Placed<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let (Some(layout), Some(now)) = (&state.layout, state.now) else {
            return;
        };
        let style = (self.0.style)(theme);
        let tiles = state
            .motion
            .tiles(view(layout, state.scroll, viewport.height), now);
        self.draw_tiles(&tiles, layout, renderer, theme, style, viewport);
        for tile in &tiles {
            let photo = on_screen(layout.photo(tile.index, tile.bounds), viewport);
            if let Some(since) = state.empty.get(&tile.index) {
                draw_spinner(photo, *since, now, renderer, theme);
            }
        }
        let marked = [state.hovered.map(|(tile, _)| tile), state.highlighted];
        self.draw_marks(&tiles, layout, marked, renderer, theme, style, viewport);
        if let Some(marked) = self.0.marked {
            self.draw_veil(marked, &tiles, layout, renderer, style, viewport);
        }
    }
}

impl<Message> Tiles<'_, Message> {
    /// What goes over the photos: the one that plays, badges, and the border of
    /// the `marked` ones, under the pointer and at the arrow keys.
    #[allow(clippy::too_many_arguments)]
    fn draw_marks(
        &self,
        tiles: &[Tile],
        layout: &Layout,
        marked: [Option<usize>; 2],
        renderer: &mut Renderer,
        theme: &Theme,
        style: Style,
        viewport: &Rectangle,
    ) {
        let place = |tile: &Tile| on_screen(layout.photo(tile.index, tile.bounds), viewport);
        if let Some((index, player)) = &self.0.playing
            && let Some(tile) = tiles.iter().find(|tile| tile.index == *index)
        {
            renderer.with_layer(*viewport, |renderer| {
                draw_element(player, place(tile), renderer, theme, viewport);
            });
        }
        renderer.with_layer(*viewport, |renderer| {
            for tile in tiles {
                let photo = place(tile);
                if let Some(badge) = (self.0.badge)(tile.index) {
                    badge.draw(renderer, photo, *viewport);
                }
                if marked.contains(&Some(tile.index)) {
                    renderer.fill_quad(
                        Quad {
                            bounds: photo,
                            border: style.hovered,
                            ..Quad::default()
                        },
                        Color::TRANSPARENT,
                    );
                }
            }
        });
    }

    /// Light up the photo of the file `marked` and dim the others, with everything
    /// on them. Nothing is dimmed while that photo is out of sight.
    fn draw_veil(
        &self,
        marked: &Path,
        tiles: &[Tile],
        layout: &Layout,
        renderer: &mut Renderer,
        style: Style,
        viewport: &Rectangle,
    ) {
        let is_marked = |tile: &Tile| self.0.files[tile.index] == marked;
        if !tiles.iter().any(is_marked) {
            return;
        }
        renderer.with_layer(*viewport, |renderer| {
            for tile in tiles {
                let (bounds, color) = if is_marked(tile) {
                    (layout.photo(tile.index, tile.bounds), style.marked)
                } else {
                    (tile.bounds, style.dimmed)
                };
                fill(renderer, on_screen(bounds, viewport), color);
            }
        });
    }

    fn draw_tiles(
        &self,
        tiles: &[Tile],
        layout: &Layout,
        renderer: &mut Renderer,
        theme: &Theme,
        style: Style,
        viewport: &Rectangle,
    ) {
        let mut photos = Vec::with_capacity(tiles.len());
        for tile in tiles {
            let bounds = layout.photo(tile.index, tile.bounds);
            match (self.0.picture)(tile.index) {
                Some(Shown { texture, shrink }) => photos.push(Photo {
                    texture,
                    bounds: bounds + Vector::new(GAP, 0.0),
                    shrink,
                }),
                None => fill(
                    renderer,
                    on_screen(tile.bounds, viewport),
                    style.placeholder,
                ),
            }
        }
        // Sized to the view, since a GPU viewport can't be as tall as a folder.
        let surface: Element<'_, ()> = Photos(photos).view();
        draw_element(&surface, *viewport, renderer, theme, viewport);
    }
}

/// Draw a surface that keeps no state of its own.
fn draw_element<Message>(
    element: &Element<'_, Message>,
    bounds: Rectangle,
    renderer: &mut Renderer,
    theme: &Theme,
    viewport: &Rectangle,
) {
    let node = Node::new(bounds.size()).move_to(bounds.position());
    element.as_widget().draw(
        &Tree::new(element),
        renderer,
        theme,
        &renderer::Style::default(),
        Placed::new(&node),
        mouse::Cursor::Unavailable,
        viewport,
    );
}

/// Draw the spinner of a photo that has been empty since `since`, if the photo
/// has room for it.
fn draw_spinner(
    photo: Rectangle,
    since: Instant,
    now: Instant,
    renderer: &mut Renderer,
    theme: &Theme,
) {
    let size = Size::new(SPINNER_SIZE, SPINNER_SIZE);
    if photo.width < size.width || photo.height < size.height {
        return;
    }
    if let Some(arc) = spinner::arc(renderer, theme, size, since, now) {
        let corner = photo.center() - Vector::new(size.width, size.height) * 0.5;
        renderer.with_translation(corner - Point::ORIGIN, |renderer| {
            renderer.draw_geometry(arc);
        });
    }
}

fn on_screen(tile: Rectangle, viewport: &Rectangle) -> Rectangle {
    tile + Vector::new(viewport.x + GAP, viewport.y)
}

fn fill(renderer: &mut Renderer, bounds: Rectangle, color: Color) {
    renderer.fill_quad(
        Quad {
            bounds,
            ..Quad::default()
        },
        color,
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::layout::tests::{FOLDER, LANDSCAPES, PHONE, PORTRAITS, mixed};
    use super::*;
    use crate::ui::image_surface::test_keepalive;

    const VIEW: f32 = 800.0;

    fn sizes(count: usize) -> Sizes {
        (0..count)
            .map(|index| Some([(3000, 2000), (2000, 3000), (1600, 900)][index % 3]))
            .collect()
    }

    fn opened(sizes: &Sizes, open_at: usize, width: f32) -> State {
        let mut state = State {
            open_at,
            ..State::default()
        };
        resize(&mut state, sizes, width);
        state
    }

    fn resize(state: &mut State, sizes: &Sizes, width: f32) {
        resize_at(state, sizes, width, Instant::now());
    }

    fn resize_at(state: &mut State, sizes: &Sizes, width: f32, now: Instant) {
        state.lay_out(sizes, Shape::default(), width);
        if let Some(offset) = state.settle(VIEW) {
            let height = content_height(state.layout.as_ref().unwrap());
            // What the scrollable tells the photos it scrolled to.
            state.scrolled_to(offset.min((height - VIEW).max(0.0)).round(), VIEW);
        }
        state.advance(VIEW, now);
    }

    /// Top and bottom of a photo's row on screen.
    fn row_on_screen(state: &State, tile: usize) -> (f32, f32) {
        let layout = state.layout.as_ref().unwrap();
        let row = layout.row_of(tile);
        let top = (layout.row_y(row) - state.scroll) as f32 + GAP;
        (top, top + layout.row_height(row))
    }

    #[test]
    fn a_minimized_window_comes_back_as_it_was() {
        let sizes: Sizes = (0..300)
            .map(|index: u32| Some((1000 + index * 677 % 1900, 1000 + index * 419 % 1300)))
            .collect();
        for open_at in 0..300 {
            let some = sizes.iter().enumerate();
            let some = some.map(|(index, size)| size.filter(|_| index.abs_diff(open_at) < 20));
            let mut state = opened(&some.collect(), open_at, 1000.0);
            resize(&mut state, &sizes, 1000.0);
            let before = (state.visible(VIEW), state.scroll);
            // Windows gives a minimized window no size at all.
            state.lay_out(&sizes, Shape::default(), -2.0 * GAP);
            state.settle(0.0);
            resize(&mut state, &sizes, 1000.0);
            assert_eq!((state.visible(VIEW), state.scroll), before, "{open_at}");
        }
    }

    #[test]
    fn opens_at_the_top_when_the_photo_fits_there() {
        let state = opened(&sizes(300), 0, 1000.0);
        let layout = state.layout.as_ref().unwrap();
        let rows = view(layout, 0.0, VIEW - GAP).rows();
        // The last row there is all of, which is below the middle.
        let tile = layout.tiles(rows.end - 2).start;
        let (top, bottom) = row_on_screen(&state, tile);
        assert!(top > VIEW / 2.0 && bottom + GAP <= VIEW);
        assert_eq!(opened(&sizes(300), tile, 1000.0).scroll, 0.0);
    }

    #[test]
    fn opens_with_a_deeper_photo_in_the_middle() {
        let (top, bottom) = row_on_screen(&opened(&sizes(300), 150, 1000.0), 150);
        assert!(((top + bottom) / 2.0 - VIEW / 2.0).abs() < 1.0);
    }

    #[test]
    fn opens_at_the_end_for_the_last_photo() {
        let state = opened(&sizes(300), 299, 1000.0);
        let (_, bottom) = row_on_screen(&state, 299);
        assert!((bottom + GAP - VIEW).abs() < 1.0, "ends at {bottom}");
    }

    #[test]
    fn opening_does_not_animate() {
        let state = opened(&sizes(300), 150, 1000.0);
        assert!(!state.motion.is_animating(state.now.unwrap()));
    }

    #[test]
    fn resizing_keeps_the_first_photo_in_view_and_comes_back() {
        let sizes = sizes(3000);
        let mut state = opened(&sizes, 1500, 1000.0);
        let start = state.scroll;
        let anchor = Anchor::at(state.layout.as_ref().unwrap(), start);
        for step in 1..=120 {
            resize(&mut state, &sizes, 1000.0 - 4.0 * step as f32);
            let (top, bottom) = row_on_screen(&state, anchor.tile);
            assert!(top <= GAP + 1.0 && bottom > 0.0, "at {top} to {bottom}");
        }
        resize(&mut state, &sizes, 1000.0);
        assert_eq!(state.scroll, start);
    }

    #[test]
    fn resizing_keeps_the_top_row_starting_with_the_same_photo() {
        let sizes = sizes(3000);
        let mut state = opened(&sizes, 1500, 1000.0);
        let starts_row = |state: &State, tile: usize| {
            let layout = state.layout.as_ref().unwrap();
            layout.tiles(layout.row_of(tile)).start == tile
        };
        let first = Anchor::at(state.layout.as_ref().unwrap(), state.scroll).tile;
        for step in 1..=60 {
            resize(&mut state, &sizes, 1000.0 + 7.0 * step as f32);
            assert!(starts_row(&state, first), "step {step}");
        }

        // Scrolling moves nothing, and the next resize holds the new top row.
        let before = state.layout.clone().unwrap();
        state.scrolled_to(state.offset + 1000.0, VIEW);
        resize(&mut state, &sizes, 1420.0);
        assert!(Arc::ptr_eq(&before, state.layout.as_ref().unwrap()));
        let second = Anchor::at(&before, state.scroll).tile;
        assert_ne!(first, second);
        for step in 1..=60 {
            resize(&mut state, &sizes, 1420.0 - 7.0 * step as f32);
            assert!(starts_row(&state, second), "step {step}");
        }
    }

    #[test]
    fn a_small_resize_moves_no_photo_to_another_row() {
        let sizes = mixed(&FOLDER, 3000);
        let mut state = opened(&sizes, 1500, 1000.0);
        let starts = |state: &State| -> Vec<usize> {
            let layout = state.layout.as_ref().unwrap();
            let first = layout.row_of(1500);
            let rows = first..first + 5;
            rows.map(|row| layout.tiles(row).start).collect()
        };
        let before = starts(&state);
        for width in [1001.0, 1010.0, 1030.0, 1000.0, 970.0] {
            resize(&mut state, &sizes, width);
            assert_eq!(starts(&state), before, "{width} wide");
        }
    }

    #[test]
    fn a_photo_joining_the_row_above_does_not_move_the_view() {
        let sizes = sizes(300);
        let mut state = opened(&sizes, 0, 700.0);
        let layout = state.layout.clone().unwrap();
        // A quarter of the way down the second row.
        let quarter = layout.row_y(1) as f32 + GAP + layout.row_height(1) / 4.0;
        state.scrolled_to(quarter, VIEW);
        state.advance(VIEW, Instant::now());

        let mut joined = 0;
        let mut pin = layout.tiles(1).start;
        for step in 1..=400 {
            let before = state.layout.clone().unwrap();
            let was = state
                .motion
                .tiles(view(&before, state.scroll, VIEW), Instant::now());
            resize(&mut state, &sizes, 700.0 + 4.0 * step as f32);
            let held = state.anchor.unwrap().tile;
            let (top, bottom) = row_on_screen(&state, held);
            let above = -top / (bottom - top);
            assert!((above - 0.25).abs() < 0.01, "step {step}: {above} is above");
            if held != pin {
                joined += 1;
                // It starts out where it was.
                let now = state.now.unwrap();
                let was = was.iter().find(|tile| tile.index == pin).unwrap().bounds;
                let layout = state.layout.as_ref().unwrap();
                let shown = state.motion.tiles(view(layout, state.scroll, VIEW), now);
                let near = |tile: &Tile| {
                    (tile.bounds.x - was.x).abs() < 20.0 && (tile.bounds.y - was.y).abs() < 20.0
                };
                assert!(shown.iter().any(|tile| tile.index == pin && near(tile)));
                pin = held;
            }
        }
        assert!(joined > 0);
    }

    #[test]
    fn scrolling_picks_a_new_photo_to_hold() {
        let sizes = sizes(3000);
        let mut state = opened(&sizes, 1500, 1000.0);
        resize(&mut state, &sizes, 990.0);
        assert!(state.anchor.is_some());
        state.scrolled_to(state.offset, VIEW);
        assert!(state.anchor.is_some());
        state.scrolled_to(state.offset + 60.0, VIEW);
        assert!(state.anchor.is_none());
    }

    #[test]
    fn a_gallery_resized_at_the_top_stays_there() {
        let sizes = sizes(40);
        let mut state = opened(&sizes, 0, 1000.0);
        for step in 0..=900 {
            resize(&mut state, &sizes, 1400.0 - step as f32);
            assert_eq!(state.scroll, 0.0, "{} wide", 1400 - step);
        }
    }

    #[test]
    fn an_empty_folder_opens_and_resizes() {
        let sizes = sizes(0);
        let mut state = opened(&sizes, 0, 1000.0);
        resize(&mut state, &sizes, 500.0);
        assert_eq!(state.scroll, 0.0);
    }

    #[test]
    fn moving_photos_come_to_rest() {
        let sizes = sizes(300);
        let mut state = opened(&sizes, 0, 1000.0);
        resize(&mut state, &sizes, 700.0);
        let now = state.now.unwrap();
        assert!(state.motion.is_animating(now));
        state.advance(VIEW, now + Duration::from_millis(200));
        assert!(!state.motion.is_animating(state.now.unwrap()));
    }

    fn shown(state: &State, now: Instant) -> Vec<Tile> {
        let layout = state.layout.as_ref().unwrap();
        state.motion.tiles(view(layout, state.scroll, VIEW), now)
    }

    /// Neighbors in a row and rows above each other are exactly a gap apart, and
    /// the rows leave no part of the view open.
    fn assert_rigid(state: &State, now: Instant, case: &str) {
        let layout = state.layout.as_ref().unwrap();
        let mut tiles = shown(state, now);
        tiles.sort_by(|a, b| {
            let (a, b) = (a.bounds, b.bounds);
            a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
        });
        let rows: Vec<_> = tiles.chunk_by(|a, b| a.bounds.y == b.bounds.y).collect();
        for row in &rows {
            for pair in row.windows(2) {
                let (a, b) = (pair[0].bounds, pair[1].bounds);
                let gap = b.x - a.x - a.width;
                assert!((gap - GAP).abs() < 0.01, "{gap} between photos, {case}");
                assert_eq!(pair[0].index + 1, pair[1].index, "{case}");
                assert_eq!(a.height, b.height, "{case}");
            }
            let (first, last) = (row[0], row[row.len() - 1]);
            let end = last.bounds.x + last.bounds.width;
            assert!(first.index == 0 || first.bounds.x <= 0.05, "{case}");
            let is_last = last.index + 1 == layout.len();
            assert!(is_last || end >= layout.width() - 0.05, "{case}");
        }
        for pair in rows.windows(2) {
            let (a, b) = (pair[0][0].bounds, pair[1][0].bounds);
            let gap = b.y - a.y - a.height;
            assert!((gap - GAP).abs() < 0.01, "{gap} between rows, {case}");
        }
    }

    /// Drag the window edge between two widths at `speed` pixels a second. Returns
    /// how often the layout changed while photos were still moving.
    fn drag(sizes: &Sizes, open_at: usize, across: (f32, f32), speed: f32) -> usize {
        let frame = Duration::from_secs(1) / 60;
        let step = speed / 60.0 * (across.1 - across.0).signum();
        let mut state = opened(sizes, open_at, across.0);
        let mut now = Instant::now();
        let mut interrupted = 0;
        for at in 1..=((across.1 - across.0) / step) as usize {
            now += frame;
            interrupted += usize::from(state.motion.is_animating(now));
            let was = state.layout.as_ref().unwrap().width();
            let before = shown(&state, now);
            let width = (across.0 + step * at as f32).round();
            resize_at(&mut state, sizes, width, now);
            let case = format!("{width} wide at {speed} pixels a second, from {open_at}");
            assert_rigid(&state, now, &case);

            // Rows that keep their photos grow and shrink with the edge, which
            // moves what is beside and below. Nothing else moves a photo.
            let after = shown(&state, now);
            let slack = Vector::new(3.0 * step.abs(), 2.0 * step.abs() * VIEW / width);
            let screen = Rectangle::with_size(Size::new(width.min(was), VIEW));
            let stays = |from: &Tile, to: &[Tile]| {
                let part = from.bounds.intersection(&screen).unwrap_or_default();
                part.width <= slack.x + 1.0
                    || part.height <= slack.y + 1.0
                    || to.iter().any(|other| {
                        let moved = other.bounds.position() - from.bounds.position();
                        other.index == from.index
                            && moved.x.abs() <= slack.x + 1.0
                            && moved.y.abs() <= slack.y + 1.0
                    })
            };
            for tile in &before {
                assert!(stays(tile, &after), "{tile:?} is gone, {case}");
            }
            for tile in &after {
                assert!(stays(tile, &before), "{tile:?} came from nowhere, {case}");
            }
        }
        interrupted
    }

    fn drag_every_way(mix: &[(u32, u32)]) {
        let sizes = mixed(mix, 120);
        for speed in [100.0, 400.0, 800.0, 2000.0] {
            let mut interrupted = 0;
            for across in [(700.0, 1700.0), (1700.0, 700.0)] {
                for open_at in [0, 60, 119] {
                    interrupted += drag(&sizes, open_at, across, speed);
                }
            }
            assert!(interrupted > 100, "{interrupted} at {speed}");
        }
    }

    #[test]
    fn dragging_a_folder_keeps_photos_locked_together() {
        drag_every_way(&FOLDER);
    }

    #[test]
    fn dragging_landscapes_keeps_photos_locked_together() {
        drag_every_way(&LANDSCAPES);
    }

    #[test]
    fn dragging_portraits_keeps_photos_locked_together() {
        drag_every_way(&PORTRAITS);
    }

    #[test]
    fn dragging_phone_photos_keeps_photos_locked_together() {
        drag_every_way(&PHONE);
    }

    #[test]
    fn jumping_between_widths_keeps_photos_locked_together() {
        for mix in [&FOLDER[..], &LANDSCAPES, &PORTRAITS, &PHONE] {
            let sizes = mixed(mix, 120);
            for open_at in [0, 60, 119] {
                let mut state = opened(&sizes, open_at, 1000.0);
                let mut now = Instant::now();
                for jump in 0..60_u64 {
                    let mixed = jump.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
                    let width = (500 + mixed % 1900) as f32;
                    resize_at(&mut state, &sizes, width, now);
                    // Up to 130 of the 150 ms, so the next jump interrupts this one.
                    for _ in 0..=mixed % 7 {
                        assert_rigid(&state, now, &format!("jump {jump} from {open_at}"));
                        now += Duration::from_millis(18);
                    }
                }
            }
        }
    }

    #[test]
    fn scrolling_during_a_slide_keeps_photos_locked_together() {
        let sizes = mixed(&FOLDER, 400);
        let mut state = opened(&sizes, 200, 1000.0);
        let mut now = Instant::now();
        resize_at(&mut state, &sizes, 1500.0, now);
        for by in [150.0, 2000.0, -900.0, -3000.0] {
            now += Duration::from_millis(30);
            state.scrolled_to((state.offset + by).max(0.0), VIEW);
            state.advance(VIEW, now);
            assert!(state.motion.is_animating(now));
            assert_rigid(&state, now, &format!("scrolled by {by}"));
        }
    }

    #[test]
    fn sizes_that_arrive_keep_photos_locked_together() {
        let known = mixed(&FOLDER, 120);
        let read = |count: usize| -> Sizes {
            let sizes = known.iter().enumerate();
            sizes
                .map(|(index, size)| size.filter(|_| index.abs_diff(60) < count))
                .collect()
        };
        let mut state = opened(&read(2), 60, 1300.0);
        let mut now = Instant::now();
        for count in 3..60 {
            now += Duration::from_millis(40);
            resize_at(&mut state, &read(count), 1300.0, now);
            assert_rigid(&state, now, &format!("{count} sizes known"));
        }
    }

    /// A gallery of files that come, go and move, with sizes that go by name.
    struct Folder {
        state: State,
        names: Vec<usize>,
        /// By name.
        sizes: Sizes,
        now: Instant,
    }

    impl Folder {
        fn new(count: usize, open_at: usize) -> Self {
            let sizes = mixed(&FOLDER, 1000);
            let mut state = opened(&sizes[..count].into(), open_at, 1200.0);
            state.files = files(0..count);
            Self {
                now: state.now.unwrap(),
                names: (0..count).collect(),
                sizes,
                state,
            }
        }

        fn change(&mut self, change: impl FnOnce(&mut Vec<usize>)) {
            change(&mut self.names);
            self.state.follow(&files(self.names.clone()));
            let sizes = self.names.iter().map(|name| self.sizes[*name]);
            resize_at(&mut self.state, &sizes.collect(), 1200.0, self.now);
        }

        /// What is on screen, by name.
        fn shown(&self) -> Vec<(usize, Rectangle)> {
            let screen = Rectangle::with_size(Size::new(1200.0, VIEW));
            let tiles = shown(&self.state, self.now).into_iter();
            tiles
                .filter(|tile| tile.bounds.intersects(&screen))
                .map(|tile| (self.names[tile.index], tile.bounds))
                .collect()
        }

        /// The names in the row of `name`.
        fn row(&self, name: usize) -> Vec<usize> {
            let layout = self.state.layout.as_ref().unwrap();
            let tile = self.names.iter().position(|other| *other == name);
            let row = layout.tiles(layout.row_of(tile.unwrap()));
            row.map(|tile| self.names[tile]).collect()
        }

        /// Let the photos slide until they rest, locked together all the way.
        fn slide(&mut self, case: &str) {
            for _ in 0..12 {
                assert_rigid(&self.state, self.now, case);
                self.now += Duration::from_millis(16);
                self.state.advance(VIEW, self.now);
            }
            assert!(!self.state.motion.is_animating(self.now), "{case}");
            let layout = self.state.layout.as_ref().unwrap();
            let view = view(layout, self.state.scroll, VIEW);
            for (name, at) in self.shown() {
                let tile = self.names.iter().position(|other| *other == name).unwrap();
                let rest = view.rest(layout.row_of(tile), tile);
                assert!(is_near(at, rest), "{case}");
            }
        }
    }

    fn is_near(a: Rectangle, b: Rectangle) -> bool {
        let sides = |of: Rectangle| [of.x, of.y, of.width, of.height];
        let mut pairs = sides(a).into_iter().zip(sides(b));
        pairs.all(|(a, b)| (a - b).abs() < 0.5)
    }

    #[test]
    fn photos_slide_into_place_after_one_goes() {
        for open_at in [0, 60, 119] {
            let in_view = Folder::new(120, open_at).shown();
            for (gone, _) in in_view {
                let mut folder = Folder::new(120, open_at);
                let before = folder.shown();
                let (_, place) = *before.iter().find(|(name, _)| *name == gone).unwrap();
                let row = folder.row(gone);
                folder.change(|names| names.retain(|name| *name != gone));

                let case = format!("{gone} went, from {open_at}");
                assert!(folder.state.motion.is_animating(folder.now), "{case}");
                // Only what was beside it in its row closes up at once. All else
                // starts out where it was.
                let after = folder.shown();
                for (name, was) in &before {
                    let closes_up = row.contains(name) && was.x >= place.x;
                    let stays = after.iter().any(|(n, is)| n == name && is_near(*was, *is));
                    assert!(closes_up || stays, "{name} jumped, {case}");
                }
                folder.slide(&case);
            }
        }
    }

    #[test]
    fn photos_slide_into_place_after_one_moves_or_comes() {
        let open_at = 150;
        let folder = Folder::new(300, open_at);
        let shown = folder.shown();
        let moved = shown[shown.len() / 2].0;
        for (from, to) in [(moved, 0), (moved, 299), (moved, moved + 4), (0, moved)] {
            let mut folder = Folder::new(300, open_at);
            let before = folder.shown();
            let rows = [folder.row(from), folder.row(to)].concat();
            folder.change(|names| {
                let name = names.remove(from);
                names.insert(to, name);
            });
            let case = format!("{from} moved to {to}");
            assert!(folder.state.motion.is_animating(folder.now), "{case}");
            let after = folder.shown();
            for (name, was) in &before {
                let stays = after.iter().any(|(n, is)| n == name && is_near(*was, *is));
                assert!(rows.contains(name) || stays, "{name} jumped, {case}");
            }
            folder.slide(&case);
        }

        let mut folder = Folder::new(300, open_at);
        folder.change(|names| names.insert(moved, 500));
        assert!(folder.state.motion.is_animating(folder.now));
        folder.slide("a file came");
    }

    #[test]
    fn files_that_go_during_a_slide_keep_photos_locked_together() {
        for open_at in [0, 150, 299] {
            let mut folder = Folder::new(300, open_at);
            for step in 0..60_u64 {
                let random = step.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
                let shown = folder.shown();
                let (name, _) = shown[random as usize % shown.len()];
                folder.change(|names| names.retain(|other| *other != name));
                for _ in 0..=random % 7 {
                    assert_rigid(&folder.state, folder.now, &format!("step {step}"));
                    folder.now += Duration::from_millis(18);
                    folder.state.advance(VIEW, folder.now);
                }
            }
            folder.slide("the last one");
        }
    }

    #[test]
    fn a_renamed_photo_stays_where_it_is() {
        let mut folder = Folder::new(300, 150);
        let shown = folder.shown();
        let renamed = shown[shown.len() / 2].0;
        folder.state.highlighted = Some(renamed);
        // It is as large as before, under a name of its own.
        let as_large = |name: &usize| folder.sizes[*name] == folder.sizes[renamed];
        let new = (300..1000).find(as_large).unwrap();
        folder.change(|names| names[renamed] = new);
        assert!(!folder.state.motion.is_animating(folder.now));
        assert_eq!(folder.state.highlighted, Some(renamed));
        let after = folder.shown().into_iter();
        let after = after.map(|(name, at)| (if name == new { renamed } else { name }, at));
        assert!(after.eq(shown));
    }

    #[test]
    fn a_slide_goes_on_when_the_same_files_are_listed_again() {
        let mut folder = Folder::new(300, 150);
        let gone = folder.shown()[3].0;
        folder.change(|names| names.retain(|name| *name != gone));
        folder.now += Duration::from_millis(50);
        folder.state.advance(VIEW, folder.now);
        let before = folder.shown();
        folder.change(|_| {});
        assert!(folder.state.motion.is_animating(folder.now));
        assert_eq!(folder.shown(), before);
    }

    fn files(names: impl IntoIterator<Item = usize>) -> Arc<[PathBuf]> {
        names
            .into_iter()
            .map(|name| PathBuf::from(format!("{name}.png")))
            .collect()
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Told {
        View(Vec<Visible>, f32),
        Rest(Option<usize>),
        Open(usize),
        OpenBeside(usize),
        Menu(usize),
    }

    fn contents(count: usize, interactive: bool) -> Contents<'static, Told> {
        Contents {
            files: files(0..count),
            sizes: sizes(count),
            shape: Shape::default(),
            open_at: 0,
            current: 0,
            scale: 2.0,
            picture: Box::new(|_| None),
            loading: Box::new(|_| false),
            badge: Box::new(|_| None),
            playing: None,
            interactive,
            marked: None,
            style: |_| Style {
                placeholder: Color::WHITE,
                hovered: Border::default(),
                marked: MARKED,
                dimmed: Color::BLACK.scale_alpha(0.6),
            },
            on_view: Box::new(Told::View),
            on_rest: Box::new(Told::Rest),
            on_open: Box::new(Told::Open),
            on_open_beside: Box::new(Told::OpenBeside),
            on_menu: Some(Box::new(Told::Menu)),
            on_wheel: None,
        }
    }

    const MARKED: Color = Color::from_rgb(1.0, 0.0, 0.0);

    fn redraw() -> Event {
        Event::Window(window::Event::RedrawRequested(Instant::now()))
    }

    fn mouse(event: mouse::Event) -> Event {
        Event::Mouse(event)
    }

    const PRESS: mouse::Event = mouse::Event::ButtonPressed(mouse::Button::Left);
    const RELEASE: mouse::Event = mouse::Event::ButtonReleased(mouse::Button::Left);

    #[test]
    fn it_tells_what_is_in_view_once() {
        let mut ui = iced_test::simulator(gallery(contents(300, true)));
        let _ = ui.simulate([redraw(), redraw()]);
        let told: Vec<Told> = ui.into_messages().collect();
        let [Told::View(tiles, 2.0)] = told.as_slice() else {
            panic!("{told:?}");
        };
        let mut seen: Vec<usize> = tiles.iter().map(|tile| tile.index).collect();
        assert_ne!(seen[0], 0, "the middle comes first");
        seen.sort_unstable();
        assert!(seen.len() < 40 && seen.iter().copied().eq(0..seen.len()));
        // Twice the row height at two physical pixels to a logical one.
        assert!(tiles.iter().all(|tile| tile.size.1 > 250));
    }

    #[test]
    fn a_click_opens_the_photo_under_it() {
        let mut ui = iced_test::simulator(gallery(contents(300, true)));
        ui.point_at(Point::new(20.0, 20.0));
        let _ = ui.simulate([redraw(), mouse(PRESS), mouse(RELEASE)]);
        let told: Vec<Told> = ui.into_messages().collect();
        assert_eq!(told[1..], [Told::Open(0)]);
    }

    /// What the gallery says to each of `events` in turn, with the pointer at `at`.
    fn told_at(at: Point, contents: Contents<'static, Told>, events: &[Event]) -> Vec<Told> {
        let mut ui = iced_test::simulator(gallery(contents));
        ui.point_at(at);
        let _ = ui.simulate([redraw()]);
        let _ = ui.simulate(events.iter().cloned());
        let told = ui.into_messages();
        told.filter(|told| !matches!(told, Told::View(..)))
            .collect()
    }

    /// A press and release of `button`.
    fn click(button: mouse::Button) -> [Event; 2] {
        [
            mouse(mouse::Event::ButtonPressed(button)),
            mouse(mouse::Event::ButtonReleased(button)),
        ]
    }

    /// The middle of the second photo, and points in the gaps beside and below it.
    fn on_and_beside_a_photo() -> (Point, [Point; 2]) {
        let layout = Layout::new(sizes(300), Shape::default(), 1024.0 - 2.0 * GAP);
        let (left, width) = layout.span(0, 1);
        let (left, height) = (left + GAP, layout.row_height(0));
        let middle = Point::new(left + width / 2.0, GAP + height / 2.0);
        let beside = Point::new(left - GAP / 2.0, middle.y);
        let below = Point::new(middle.x, GAP + height + GAP / 2.0);
        (middle, [beside, below])
    }

    #[test]
    fn each_button_tells_what_to_do_with_the_photo_under_it() {
        let (photo, gaps) = on_and_beside_a_photo();
        for (button, told) in [
            (mouse::Button::Left, Told::Open(1)),
            (mouse::Button::Middle, Told::OpenBeside(1)),
            (mouse::Button::Right, Told::Menu(1)),
        ] {
            let at = |at| told_at(at, contents(300, true), &click(button));
            assert_eq!(at(photo), [told]);
            for gap in gaps {
                assert_eq!(at(gap), [], "{button:?} at {gap}");
            }
        }
    }

    #[test]
    fn a_menu_can_move_to_another_photo_but_nothing_else_reacts() {
        let (photo, gaps) = on_and_beside_a_photo();
        let under_menu = |at, button| told_at(at, contents(300, false), &click(button));
        assert_eq!(under_menu(photo, mouse::Button::Right), [Told::Menu(1)]);
        assert_eq!(under_menu(gaps[0], mouse::Button::Right), []);
        assert_eq!(under_menu(photo, mouse::Button::Left), []);
        assert_eq!(under_menu(photo, mouse::Button::Middle), []);
    }

    /// Show each of `steps` in turn, with the pointer at `at`. Returns what they
    /// said and how the last one looks.
    fn in_turn(
        at: mouse::Cursor,
        steps: impl IntoIterator<Item = (Contents<'static, Told>, Vec<Event>)>,
    ) -> (Vec<Told>, Vec<u8>) {
        use iced::advanced::renderer::Headless;
        use iced_runtime::user_interface::{Cache, UserInterface};
        let mut renderer = renderer();
        let mut cache = Cache::new();
        let mut told = Vec::new();
        let mut steps = steps.into_iter().peekable();
        while let Some((contents, events)) = steps.next() {
            let size = Size::new(1024.0, 768.0);
            let page = gallery(contents);
            let mut ui = UserInterface::build(page, size, cache, &mut renderer);
            let clipboard = &mut iced::advanced::clipboard::Null;
            let _ = ui.update(&events, at, &mut renderer, clipboard, &mut told);
            if steps.peek().is_none() {
                let style = renderer::Style::default();
                ui.draw(&mut renderer, &Theme::Dark, &style, at);
            }
            cache = ui.into_cache();
        }
        let pixels = renderer.screenshot(Size::new(1024, 768), 1.0, Color::BLACK);
        told.retain(|told| !matches!(told, Told::View(..)));
        (told, pixels)
    }

    #[test]
    fn a_click_that_starts_before_a_menu_or_under_it_opens_nothing() {
        let press = || mouse(PRESS);
        // The menu is open during the second step.
        for (before, during, opened) in [
            (vec![press()], vec![], vec![]),
            (vec![], vec![press()], vec![]),
            (vec![], vec![], vec![Told::Open(0)]),
        ] {
            let after = if opened.is_empty() {
                vec![mouse(RELEASE)]
            } else {
                vec![press(), mouse(RELEASE)]
            };
            let steps = [(before, true), (during, false), (after, true)];
            let steps = steps.map(|(events, interactive)| {
                let events = [redraw()].into_iter().chain(events).collect();
                (contents(300, interactive), events)
            });
            let at = mouse::Cursor::Available(Point::new(20.0, 20.0));
            let mut told = in_turn(at, steps).0;
            told.retain(|told| matches!(told, Told::Open(_)));
            assert_eq!(told, opened);
        }
    }

    #[test]
    fn the_highlight_is_still_there_after_a_menu() {
        let key = |key| iced_test::simulator::press_key(key, None);
        let steps = [
            (contents(300, true), vec![redraw(), key(Named::ArrowDown)]),
            (contents(300, true), vec![redraw(), key(Named::ArrowRight)]),
            (contents(300, false), vec![redraw(), key(Named::ArrowRight)]),
            (contents(300, true), vec![redraw(), key(Named::Enter)]),
        ];
        let (told, _) = in_turn(mouse::Cursor::Unavailable, steps);
        assert_eq!(told.last(), Some(&Told::Open(1)));
    }

    /// The gallery as it looks with the menu open on `marked`.
    fn drawn_with(files: Arc<[PathBuf]>, marked: Option<&'static str>) -> Vec<u8> {
        let badge: &'static Badge = Box::leak(Box::new(Badge::animation()));
        let contents = Contents {
            files,
            marked: marked.map(Path::new),
            badge: Box::new(move |_| Some(badge)),
            ..contents(300, false)
        };
        in_turn(mouse::Cursor::Unavailable, [(contents, vec![redraw()])]).1
    }

    #[test]
    fn the_light_moves_with_its_photo() {
        let start = Instant::now();
        // Which pixels are lit so long after the first photo went.
        let lit = |after: u64| -> Vec<(usize, usize)> {
            let marked = Some(Path::new("7.png"));
            let frame = |at| vec![Event::Window(window::Event::RedrawRequested(at))];
            let before = Contents {
                marked,
                ..contents(300, false)
            };
            let changed = || Contents {
                files: files(1..300),
                marked,
                ..contents(299, false)
            };
            let steps = [
                (before, frame(start)),
                (changed(), frame(start)),
                (changed(), frame(start + Duration::from_millis(after))),
            ];
            let (_, pixels) = in_turn(mouse::Cursor::Unavailable, steps);
            let (pixels, _) = pixels.as_chunks::<4>();
            assert!(!pixels.iter().any(|pixel| pixel[..3] == [255; 3]));
            let lit = (0..pixels.len()).filter(|at| pixels[*at][..3] == [255, 0, 0]);
            let lit = lit.map(|at| (at % 1024, at / 1024));
            // The scrollbar lies over the photos in the gap at the edge.
            lit.filter(|(x, _)| *x < 1024 - GAP as usize).collect()
        };
        let [first, sliding, rest] = [0, 60, 1000].map(lit);
        assert!(!first.is_empty() && !sliding.is_empty() && !rest.is_empty());
        assert!(first != sliding && sliding != rest);
        // One whole photo, wherever it is.
        for lit in [first, sliding, rest] {
            let (xs, ys) = (lit.iter().map(|at| at.0), lit.iter().map(|at| at.1));
            let width = xs.clone().max().unwrap() - xs.min().unwrap() + 1;
            let height = ys.clone().max().unwrap() - ys.min().unwrap() + 1;
            assert_eq!(lit.len(), width * height);
        }
    }

    #[test]
    fn the_marked_photo_is_light_and_the_others_dimmed() {
        let layout = Layout::new(sizes(300), Shape::default(), 1024.0 - 2.0 * GAP);
        let rows = view(&layout, 0.0, 768.0).rows();
        // The pixels of each photo in view, without its edge.
        let photo = |pixels: &[u8], tile: usize| -> Vec<[u8; 3]> {
            let place = view(&layout, 0.0, 768.0).rest(layout.row_of(tile), tile);
            let xs = (place.x + GAP) as usize + 2..(place.x + GAP + place.width) as usize - 2;
            let ys = place.y as usize + 2..(place.y + place.height).min(768.0) as usize - 2;
            let at = |x: usize, y: usize| 4 * (y * 1024 + x);
            ys.flat_map(|y| xs.clone().map(move |x| at(x, y)))
                .map(|at| [pixels[at], pixels[at + 1], pixels[at + 2]])
                .collect()
        };
        let plain = drawn_with(files(0..300), None);
        assert!(photo(&plain, 1).contains(&[255; 3]));

        let in_view = layout.tiles(rows.start).start..layout.tiles(rows.end).start;
        for (list, marked) in [(files(0..300), 1), (files(1..301), 0)] {
            let pixels = drawn_with(list, Some("1.png"));
            for tile in in_view.clone() {
                let photo = photo(&pixels, tile);
                if tile == marked {
                    assert!(photo.iter().all(|pixel| *pixel == [255, 0, 0]));
                } else {
                    // The badge too, which is as white as the photo.
                    let brightest = photo.iter().flatten().max().unwrap();
                    assert!((100..=104).contains(brightest), "{tile}: {brightest}");
                }
            }
            // The gaps stay as they are.
            let gap = |pixels: &[u8]| pixels[4 * 1024 * 2..4 * 1024 * 3].to_vec();
            assert_eq!(gap(&pixels), gap(&plain));
        }
        // There is nothing to stand back for when it's out of sight.
        assert!(drawn_with(files(0..300), Some("299.png")) == plain);
    }

    #[test]
    fn a_press_that_ends_elsewhere_opens_nothing() {
        let mut ui = iced_test::simulator(gallery(contents(300, true)));
        ui.point_at(Point::new(20.0, 20.0));
        let _ = ui.simulate([redraw(), mouse(PRESS)]);
        ui.point_at(Point::new(20.0, 500.0));
        let _ = ui.simulate([mouse(RELEASE)]);
        assert!(!ui.into_messages().any(|told| matches!(told, Told::Open(_))));
    }

    #[test]
    fn nothing_responds_under_a_menu() {
        let mut ui = iced_test::simulator(gallery(contents(300, false)));
        ui.point_at(Point::new(20.0, 20.0));
        let _ = ui.simulate([redraw(), mouse(PRESS), mouse(RELEASE)]);
        let _ = ui.tap_key(Named::End);
        assert_eq!(ui.into_messages().count(), 1, "only what is in view");
    }

    /// What each batch of `events` made the gallery publish, with the pointer on
    /// the first photo, and when it wants the next frame after each.
    fn told_by(events: &[Vec<Event>]) -> Vec<(Vec<Told>, window::RedrawRequest)> {
        use iced_runtime::user_interface::{Cache, State as Ui, UserInterface};
        let mut renderer = renderer();
        let (page, size) = (gallery(contents(300, true)), Size::new(1024.0, 768.0));
        let mut ui = UserInterface::build(page, size, Cache::new(), &mut renderer);
        let batches = events.iter().map(|events| {
            let mut told = Vec::new();
            let (state, _) = ui.update(
                events,
                mouse::Cursor::Available(Point::new(20.0, 20.0)),
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut told,
            );
            match state {
                Ui::Updated { redraw_request, .. } => (told, redraw_request),
                Ui::Outdated => panic!("outdated"),
            }
        });
        batches.collect()
    }

    fn frame(at: Instant) -> Event {
        Event::Window(window::Event::RedrawRequested(at))
    }

    fn wheel(pixels: f32) -> Event {
        let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: -pixels };
        mouse(mouse::Event::WheelScrolled { delta })
    }

    #[test]
    fn scrolling_only_speaks_up_when_other_photos_come_into_view() {
        const STEPS: usize = 100;
        let mut events = vec![vec![redraw()]];
        events.extend((0..STEPS).map(|_| vec![wheel(5.0), redraw()]));
        let told = told_by(&events);
        let mut last = HashMap::new();
        let mut views = 0;
        for told in told.into_iter().flat_map(|(told, _)| told) {
            let Told::View(tiles, _) = told else {
                panic!("{told:?}");
            };
            let tiles: HashMap<_, _> = tiles.iter().map(|tile| (tile.index, tile.size)).collect();
            assert_ne!(tiles, last);
            last = tiles;
            views += 1;
        }
        // It went about two rows down. Each row comes and goes once.
        assert!((3..=7).contains(&views), "{views}");
    }

    #[test]
    fn a_photo_is_rested_on_after_the_delay_without_scrolling() {
        use window::RedrawRequest;
        let start = Instant::now();
        let late = |times: u32| frame(start + 2 * times * HOVER_DELAY);
        let told = told_by(&[
            vec![redraw()],
            vec![late(1)],
            vec![late(2)],
            vec![wheel(5.0), redraw()],
            vec![wheel(5.0), redraw()],
            vec![late(3)],
        ]);
        let rests: Vec<_> = told
            .iter()
            .map(|(told, _)| {
                let rests = told.iter().filter(|told| !matches!(told, Told::View(..)));
                rests.cloned().collect::<Vec<_>>()
            })
            .collect();
        let rested = vec![Told::Rest(Some(0))];
        let moved_on = vec![Told::Rest(None)];
        assert_eq!(
            rests,
            [vec![], rested.clone(), vec![], moved_on, vec![], rested]
        );

        // One frame when the delay ends, and none once that is told.
        let RedrawRequest::At(at) = told[0].1 else {
            panic!("{:?}", told[0].1);
        };
        let delay = at - start;
        assert!(delay >= HOVER_DELAY && delay < 2 * HOVER_DELAY, "{delay:?}");
        assert_eq!(told[1].1, RedrawRequest::Wait);
    }

    /// Press a key the way the gallery does. Returns where the view starts.
    fn press(state: &mut State, key: Named) -> f64 {
        let offset = state.press(key, 0, VIEW).unwrap();
        state.scrolled_to(offset, VIEW);
        state.scroll
    }

    #[test]
    fn keys_scroll_by_view_and_end() {
        let mut state = opened(&sizes(300), 0, 1000.0);
        let furthest = furthest(state.layout.as_ref().unwrap(), VIEW);
        assert_eq!(press(&mut state, Named::PageUp), 0.0);
        assert_eq!(press(&mut state, Named::PageDown), f64::from(VIEW));
        assert_eq!(press(&mut state, Named::End), furthest);
        assert_eq!(press(&mut state, Named::PageDown), furthest);
        assert_eq!(press(&mut state, Named::Home), 0.0);
        assert_eq!(state.highlighted, None);
        assert_eq!(state.press(Named::Tab, 0, VIEW), None);
    }

    #[test]
    fn the_first_arrow_shows_where_the_highlight_starts() {
        for key in [Named::ArrowLeft, Named::ArrowDown] {
            let mut state = opened(&sizes(300), 150, 1000.0);
            let before = state.scroll;
            state.press(key, 150, VIEW);
            assert_eq!((state.highlighted, state.scroll), (Some(150), before));

            // Elsewhere it starts at the first photo that is there as a whole.
            let mut state = opened(&sizes(300), 150, 1000.0);
            state.press(key, 299, VIEW);
            let tile = state.highlighted.unwrap();
            assert_eq!(state.scroll, before);
            let (top, _) = row_on_screen(&state, tile);
            let layout = state.layout.as_ref().unwrap();
            let row = layout.row_of(tile);
            assert_eq!(layout.tiles(row).start, tile);
            assert!(top > -1.0 && top - layout.row_height(row - 1) < GAP + 1.0);
        }
    }

    #[test]
    fn arrows_walk_the_photos_and_the_rows() {
        let mut state = opened(&sizes(300), 0, 1000.0);
        let layout = state.layout.clone().unwrap();
        press(&mut state, Named::ArrowLeft);
        let mut at = |key| {
            press(&mut state, key);
            state.highlighted.unwrap()
        };
        assert_eq!(at(Named::ArrowLeft), 0);
        assert_eq!(at(Named::ArrowUp), 0);
        // On past the end of the row.
        for tile in 1..=layout.tiles(0).end {
            assert_eq!(at(Named::ArrowRight), tile);
        }
        assert_eq!(at(Named::ArrowLeft), layout.tiles(0).end - 1);

        let middle = |tile| {
            let (left, width) = layout.span(layout.row_of(tile), tile);
            left + width / 2.0
        };
        let from = layout.tiles(0).end - 1;
        let below = at(Named::ArrowDown);
        assert_eq!(layout.row_of(below), 1);
        let off = |tile| (middle(tile) - middle(from)).abs();
        assert!(layout.tiles(1).all(|tile| off(below) <= off(tile)));
        assert_eq!(layout.row_of(at(Named::ArrowUp)), 0);
        for _ in 0..layout.row_count() {
            at(Named::ArrowDown);
        }
        let last = at(Named::ArrowDown);
        assert_eq!(layout.row_of(last), layout.row_count() - 1);
        for _ in layout.tiles(layout.row_count() - 1) {
            at(Named::ArrowRight);
        }
        assert_eq!(at(Named::ArrowRight), 299);
    }

    #[test]
    fn the_view_follows_the_highlight_no_further_than_it_has_to() {
        let mut state = opened(&sizes(300), 0, 1000.0);
        let last = state.layout.as_ref().unwrap().row_count() - 1;
        press(&mut state, Named::ArrowDown);
        for key in [Named::ArrowDown, Named::ArrowUp] {
            for _ in 0..last {
                let before = state.scroll;
                press(&mut state, key);
                let (top, bottom) = row_on_screen(&state, state.highlighted.unwrap());
                let (above, below) = (top - GAP, VIEW - GAP - bottom);
                assert!(
                    above > -0.01 && below > -0.01,
                    "{above} above, {below} below"
                );
                let edge = if key == Named::ArrowDown {
                    below
                } else {
                    above
                };
                assert!(state.scroll == before || edge.abs() < 0.01, "{edge}");
            }
        }
        assert_eq!(state.scroll, 0.0);
        // It comes back from anywhere.
        state.scrolled_to(5000.0, VIEW);
        press(&mut state, Named::ArrowLeft);
        assert_eq!(state.scroll, 0.0);
    }

    #[test]
    fn the_highlight_moves_along_with_the_view() {
        let mut state = opened(&sizes(300), 0, 1000.0);
        press(&mut state, Named::ArrowDown);
        press(&mut state, Named::ArrowDown);
        let highlight = |state: &State| {
            let (top, bottom) = row_on_screen(state, state.highlighted.unwrap());
            assert!(top > -1.0 && bottom < VIEW + 1.0, "{top} to {bottom}");
            top
        };
        let before = highlight(&state);
        assert_eq!(press(&mut state, Named::PageDown), f64::from(VIEW));
        assert!((highlight(&state) - before).abs() < 300.0);
        press(&mut state, Named::End);
        assert_eq!(state.highlighted, Some(299));
        press(&mut state, Named::PageUp);
        highlight(&state);
        press(&mut state, Named::Home);
        assert_eq!((state.highlighted, state.scroll), (Some(0), 0.0));
    }

    #[test]
    fn the_highlight_keeps_its_photo() {
        let all = sizes(3000);
        let mut state = opened(&all, 1500, 1000.0);
        state.files = files(0..3000);
        state.press(Named::ArrowRight, 1500, VIEW);
        for width in [1300.0, 700.0] {
            resize(&mut state, &all, width);
            assert_eq!(state.highlighted, Some(1500));
        }
        state.follow(&files(10..3000));
        assert_eq!(state.highlighted, Some(1490));
        // The next one takes over when it goes away.
        state.follow(&files((10..3000).filter(|name| *name != 1500)));
        assert_eq!(
            state.files[state.highlighted.unwrap()],
            Path::new("1501.png")
        );
        state.follow(&files([]));
        assert_eq!(state.highlighted, None);
        assert_eq!(
            opened(&sizes(0), 0, 1000.0).press(Named::ArrowDown, 0, VIEW),
            None
        );
    }

    #[test]
    fn the_highlight_moves_no_photo() {
        let all = sizes(300);
        let known = |count: usize| -> Sizes {
            let sizes = all.iter().enumerate();
            sizes
                .map(|(index, size)| size.filter(|_| index < count))
                .collect()
        };
        let start = Instant::now();
        let steps = [(60, 1000.0), (120, 1000.0), (120, 1300.0), (300, 1300.0)];
        let walk = |highlighted: bool| {
            let mut state = opened(&known(60), 0, 1000.0);
            let mut seen = Vec::new();
            for (step, (count, width)) in (0..).zip(steps) {
                let now = start + step * Duration::from_millis(50);
                resize_at(&mut state, &known(count), width, now);
                if highlighted {
                    // Goes back and forth within the first row.
                    let key = [Named::ArrowRight, Named::ArrowLeft][step as usize % 2];
                    press(&mut state, key);
                    assert!(state.highlighted.is_some());
                    assert_rigid(&state, now, &format!("step {step}"));
                }
                seen.push((state.scroll, shown(&state, now)));
            }
            seen
        };
        assert_eq!(walk(true), walk(false));
    }

    #[test]
    fn the_highlight_looks_like_the_pointer_is_there() {
        use iced::advanced::renderer::Headless;
        use iced_runtime::user_interface::{Cache, UserInterface};
        let drawn = |key: Option<Named>, cursor: mouse::Cursor| {
            let mut renderer = renderer();
            let mut page = contents(300, true);
            page.style = |_| Style {
                placeholder: Color::BLACK,
                hovered: Border::default().width(2.0).color(Color::WHITE),
                marked: MARKED,
                dimmed: MARKED,
            };
            let size = Size::new(1000.0, 600.0);
            let mut ui = UserInterface::build(gallery(page), size, Cache::new(), &mut renderer);
            let key = key.map(|key| iced_test::simulator::press_key(key, None));
            for event in [redraw()].into_iter().chain(key).chain([redraw()]) {
                let _ = ui.update(
                    &[event],
                    cursor,
                    &mut renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut Vec::new(),
                );
            }
            let style = renderer::Style::default();
            ui.draw(&mut renderer, &Theme::Dark, &style, cursor);
            renderer.screenshot(Size::new(1000, 600), 1.0, Color::BLACK)
        };
        let away = mouse::Cursor::Unavailable;
        let hovered = drawn(None, mouse::Cursor::Available(Point::new(20.0, 20.0)));
        assert_eq!(drawn(Some(Named::ArrowRight), away), hovered);
        assert_ne!(drawn(None, away), hovered);
    }

    #[test]
    fn enter_opens_the_highlighted_photo() {
        let enter = || iced_test::simulator::press_key(Named::Enter, None);
        let down = || iced_test::simulator::press_key(Named::ArrowDown, None);
        let told = |events: Vec<Event>, interactive| {
            let mut ui = iced_test::simulator(gallery(contents(300, interactive)));
            let _ = ui.simulate(events);
            let told = ui.into_messages();
            told.filter(|told| matches!(told, Told::Open(_)))
                .collect::<Vec<_>>()
        };
        assert_eq!(told(vec![redraw(), enter()], true), []);
        assert_eq!(told(vec![redraw(), down(), enter()], true), [Told::Open(0)]);
        assert_eq!(told(vec![redraw(), down(), enter()], false), []);
    }

    #[test]
    fn a_tap_opens_a_photo_and_a_swipe_does_not() {
        use touch::Event::{FingerLifted, FingerLost, FingerMoved, FingerPressed};
        let id = touch::Finger(0);
        let from = Point::new(20.0, 300.0);
        let to = |by: f32| Point::new(20.0, 300.0 - by);
        let opened = |events: &[touch::Event]| {
            let mut ui = iced_test::simulator(gallery(contents(300, true)));
            let _ = ui.simulate([redraw()]);
            for event in events {
                let (FingerPressed { position, .. }
                | FingerMoved { position, .. }
                | FingerLifted { position, .. }
                | FingerLost { position, .. }) = *event;
                ui.point_at(position);
                let _ = ui.simulate([Event::Touch(*event)]);
            }
            ui.into_messages().any(|told| matches!(told, Told::Open(_)))
        };
        let press = FingerPressed { id, position: from };
        let swipe = |by| {
            let position = to(by);
            [
                press,
                FingerMoved { id, position },
                FingerLifted { id, position },
            ]
        };
        assert!(opened(&swipe(0.0)));
        assert!(opened(&swipe(2.0)), "no finger is that still");
        assert!(!opened(&swipe(20.0)));
        let lost = FingerLost { id, position: from };
        let lifted = FingerLifted { id, position: from };
        assert!(!opened(&[press, lost, lifted]));
    }

    #[test]
    fn a_changed_list_makes_the_pointer_rest_again() {
        let start = Instant::now();
        let mut state = opened(&sizes(300), 0, 1000.0);
        state.files = files(0..300);
        state.hovered = Some((3, 0.0));
        state.rested = true;
        state.follow(&files(1..300));
        assert_eq!((state.hovered, state.rested), (None, false));
        state.rests_at = Some(start);
        state.follow(&files(2..300));
        assert_eq!(state.rests_at, None);
    }

    #[test]
    fn a_changed_folder_leaves_the_view_at_the_same_file() {
        let before = sizes(3000);
        let mut state = opened(&before, 1500, 1000.0);
        state.files = files(0..3000);
        let layout = state.layout.clone().unwrap();
        let first = Anchor::at(&layout, state.scroll).tile;

        // Ten files at the start went away.
        state.follow(&files(10..3000));
        resize(&mut state, &before[10..].into(), 1000.0);
        let layout = state.layout.clone().unwrap();
        assert_eq!(Anchor::at(&layout, state.scroll).tile, first - 10);
        assert!(!state.motion.is_animating(state.now.unwrap()));

        // As many files, but others.
        state.follow(&files(5000..7990));
        resize(&mut state, &mixed(&FOLDER, 2990), 1000.0);
        assert!(!state.motion.is_animating(state.now.unwrap()));
    }

    #[test]
    fn a_file_that_went_away_gives_its_place_to_the_next() {
        let old = files(0..6);
        let third = |new: Vec<usize>| nearest_place(&places(&old, &files(new)), 3);
        assert_eq!(third(vec![5, 3]), Some(1));
        assert_eq!(third(vec![0, 5]), Some(1));
        assert_eq!(third(vec![0, 1]), Some(1));
        assert_eq!(third(vec![]), None);
        // Renamed.
        assert_eq!(third(vec![0, 1, 2, 9, 4, 5]), Some(3));
    }

    #[test]
    fn only_one_file_can_move_past_others_for_the_rest_to_slide() {
        let old = files(0..6);
        let order = |new: Vec<usize>| in_order(places(&old, &files(new)));
        let all = |places: [usize; 6]| Some(places.map(Some).to_vec());
        assert_eq!(order(vec![0, 1, 2, 3, 4, 5]), all([0, 1, 2, 3, 4, 5]));
        assert_eq!(order(vec![0, 7, 1, 2, 3, 4, 5]), all([0, 2, 3, 4, 5, 6]));
        let moved = |at: usize, mut places: Vec<Option<usize>>| {
            places.insert(at, None);
            Some(places)
        };
        let [a, b, c, d, e, f] = [0, 1, 2, 3, 4, 5].map(Some);
        assert_eq!(order(vec![1, 2, 3, 4, 0, 5]), moved(0, vec![a, b, c, d, f]));
        assert_eq!(order(vec![0, 4, 1, 2, 3, 5]), moved(4, vec![a, c, d, e, f]));
        assert_eq!(order(vec![5, 4, 3, 2, 1, 0]), None);
        assert_eq!(order(vec![1, 0, 3, 2, 4, 5]), None);
        assert_eq!(order(vec![7, 8, 9]), None);
        assert_eq!(order(vec![]), None);
    }

    #[test]
    fn sizes_arriving_further_down_move_nothing_in_view() {
        let known = |count: usize| -> Sizes {
            let all = sizes(3000);
            (0..3000)
                .map(|i| (i < count).then(|| all[i]).flatten())
                .collect()
        };
        let mut state = opened(&known(100), 0, 1000.0);
        for count in [150, 400, 3000] {
            resize(&mut state, &known(count), 1000.0);
            assert_eq!(state.scroll, 0.0);
            assert!(!state.motion.is_animating(state.now.unwrap()), "{count}");
        }
    }

    /// How far each batch of sizes moves the photos in view, after `scroll` from
    /// where the gallery opened. The first batch fills the view, and the rest are
    /// read from there outward.
    fn moves_as_sizes_arrive(open_at: usize, width: f32, scroll: fn(&mut State)) -> Vec<f32> {
        const COUNT: usize = 990;
        let all = mixed(&FOLDER, COUNT);
        let known = |batch: usize| -> Sizes {
            let near = |index: usize| index.abs_diff(open_at) < 80 + 14 * batch;
            let sizes = all.iter().enumerate();
            sizes
                .map(|(index, size)| size.filter(|_| near(index)))
                .collect()
        };
        let mut state = opened(&known(0), open_at, width);
        scroll(&mut state);
        let mut now = Instant::now();
        state.advance(VIEW, now);

        let mut moves = Vec::new();
        for batch in 1..=30 {
            let before = shown(&state, now);
            now += Duration::from_millis(200);
            resize_at(&mut state, &known(batch), width, now);
            let after = shown(&state, now);
            let photos = |tiles: &[Tile]| -> Vec<_> {
                let tiles = tiles.iter();
                tiles
                    .map(|tile| (tile.index, tile.bounds.x, tile.bounds.size()))
                    .collect()
            };
            assert_eq!(
                photos(&before),
                photos(&after),
                "batch {batch} from {open_at}"
            );
            moves.push(after[0].bounds.y - before[0].bounds.y);
        }
        moves
    }

    #[test]
    fn sizes_arriving_out_of_view_move_nothing_in_view() {
        type Scroll = (&'static str, fn(&mut State));
        fn wheel(state: &mut State, by: f32) {
            let end = content_height(state.layout.as_ref().unwrap()) - VIEW;
            state.scrolled_to((state.offset + by).clamp(0.0, end).round(), VIEW);
        }
        let scrolls: [Scroll; 5] = [
            ("not scrolled", |_| ()),
            ("wheel down", |state| wheel(state, 140.0)),
            ("wheel up", |state| wheel(state, -77.0)),
            ("highlight below", |state| {
                for _ in 0..4 {
                    state.press(Named::ArrowDown, state.open_at, VIEW);
                }
            }),
            ("highlight above", |state| {
                for _ in 0..4 {
                    state.press(Named::ArrowUp, state.open_at, VIEW);
                }
            }),
        ];
        for open_at in [495, 700, 989] {
            for width in [1000.0, 1333.0] {
                for (name, scroll) in scrolls {
                    let moves = moves_as_sizes_arrive(open_at, width, scroll);
                    // Less than a coordinate this size can tell apart.
                    let still = moves.iter().all(|by| by.abs() < 0.001);
                    assert!(still, "{open_at} at {width}, {name}: {moves:?}");
                }
            }
        }
    }

    #[test]
    fn the_view_stays_between_whole_pixels_until_the_user_scrolls() {
        let mut state = opened(&sizes(300), 150, 1000.0);
        state.place(1000.4, VIEW);
        assert_eq!((state.scroll, state.offset), (1000.4, 1000.0));
        state.scrolled_to(1000.0, VIEW);
        assert_eq!(state.scroll, 1000.4);
        state.scrolled_to(1010.0, VIEW);
        assert_eq!(state.scroll, 1010.0);
    }

    #[test]
    fn a_jump_shows_its_photos_at_once_while_sizes_arrive() {
        let all = sizes(300);
        let known = |count: usize| -> Sizes {
            let sizes = all.iter().enumerate();
            sizes
                .map(|(index, size)| size.filter(|_| index < count))
                .collect()
        };
        // Drawn, or already laid out again since the last frame.
        for laid_out_before in [false, true] {
            let mut state = opened(&known(100), 0, 1000.0);
            if laid_out_before {
                state.lay_out(&known(150), Shape::default(), 1000.0);
                state.settle(VIEW);
            }
            state.press(Named::PageDown, 0, VIEW).unwrap();
            resize(&mut state, &known(300), 1000.0);
            assert_eq!(state.scroll, f64::from(VIEW));
            assert!(!state.motion.is_animating(state.now.unwrap()));
        }
    }

    #[test]
    fn tiles_share_one_redraw_and_each_has_its_own_delay() {
        let sizes = sizes(300);
        let mut state = opened(&sizes, 0, 1000.0);
        let start = Instant::now();
        let delay = spinner::SPINNER_DELAY;
        let at = |after: Duration, empty: &[usize], state: &mut State| {
            state.advance(VIEW, start + after);
            state.wait(|index| empty.contains(&index), VIEW)
        };
        // Photo 299 is empty too, but out of view.
        let first = at(Duration::ZERO, &[1, 2, 299], &mut state);
        assert_eq!(first, Some(start + delay));
        assert_eq!(at(delay / 2, &[1, 2, 299], &mut state), first);

        // One that gets empty later counts from then, while the other one spins.
        let spinning = Some(spinner::next_redraw(start, start + delay));
        assert_eq!(at(delay, &[1, 3], &mut state), spinning);
        assert_eq!(at(delay, &[3], &mut state), Some(start + 2 * delay));

        assert_eq!(at(delay, &[], &mut state), None);
        assert!(state.empty.is_empty());
        // A minimized window has no height.
        assert_eq!(state.wait(|_| true, 0.0), None);
    }

    #[test]
    fn a_spinner_is_centered_and_needs_room() {
        use iced::advanced::renderer::Headless;
        let since = Instant::now();
        let painted = |width: f32| -> Vec<(u32, u32)> {
            let mut renderer = renderer();
            renderer.reset(Rectangle::with_size(Size::new(200.0, 100.0)));
            let photo = Rectangle::new(Point::new(40.0, 10.0), Size::new(width, 80.0));
            let now = since + spinner::SPINNER_DELAY;
            draw_spinner(photo, since, now, &mut renderer, &Theme::Dark);
            let pixels = renderer.screenshot(Size::new(200, 100), 1.0, Color::BLACK);
            let pixels = pixels.chunks(4).zip(0..);
            pixels
                .filter(|(pixel, _)| pixel[..3] != [0; 3])
                .map(|(_, at)| (at % 200, at / 200))
                .collect()
        };
        // In a photo from 40 to 140 and 10 to 90.
        let arc = painted(100.0);
        assert!(!arc.is_empty());
        assert!(
            arc.iter()
                .all(|(x, y)| (78..102).contains(x) && (38..62).contains(y))
        );
        assert!(!painted(SPINNER_SIZE).is_empty());
        assert!(painted(SPINNER_SIZE - 1.0).is_empty());
    }

    #[test]
    fn a_slide_asks_for_frames_until_it_ends() {
        use iced::window::RedrawRequest;
        use iced_runtime::user_interface::{Cache, State as Ui, UserInterface};
        let mut renderer = renderer();
        let mut cache = Cache::new();
        let start = Instant::now();
        let (files, sizes) = (files(0..300), sizes(300));
        let steps = [(1024.0, 0), (700.0, 0), (700.0, 50), (700.0, 2000)];
        let asked = steps.map(|(width, millis)| {
            let page = gallery(Contents {
                files: files.clone(),
                sizes: sizes.clone(),
                ..contents(300, true)
            });
            let size = Size::new(width, 768.0);
            let mut ui =
                UserInterface::build(page, size, std::mem::take(&mut cache), &mut renderer);
            let (state, _) = ui.update(
                &[frame(start + Duration::from_millis(millis))],
                mouse::Cursor::Unavailable,
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut Vec::new(),
            );
            cache = ui.into_cache();
            matches!(
                state,
                Ui::Updated {
                    redraw_request: RedrawRequest::NextFrame,
                    ..
                }
            )
        });
        assert_eq!(asked, [false, true, true, false]);
    }

    #[test]
    fn it_asks_for_frames_only_while_a_tile_in_view_is_loading() {
        use iced::window::RedrawRequest;
        use iced_runtime::user_interface::{Cache, State as Ui, UserInterface};
        let texture = test_keepalive();
        let (files, sizes) = (files(0..300), sizes(300));
        let mut renderer = renderer();
        let mut cache = Cache::new();
        let start = Instant::now();
        let mut request = |loading: fn(usize) -> bool, pictured: bool, after: Duration| {
            let texture: Weak<dyn Texture> = Arc::downgrade(&texture) as _;
            let shown = move |_| {
                pictured.then(|| Shown {
                    texture: texture.clone(),
                    shrink: false,
                })
            };
            let page = gallery(Contents {
                loading: Box::new(loading),
                picture: Box::new(shown),
                files: files.clone(),
                sizes: sizes.clone(),
                ..contents(300, true)
            });
            let size = Size::new(1024.0, 768.0);
            let mut ui =
                UserInterface::build(page, size, std::mem::take(&mut cache), &mut renderer);
            let (ui_state, _) = ui.update(
                &[Event::Window(window::Event::RedrawRequested(start + after))],
                mouse::Cursor::Unavailable,
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut Vec::new(),
            );
            cache = ui.into_cache();
            match ui_state {
                Ui::Updated { redraw_request, .. } => redraw_request,
                Ui::Outdated => panic!("outdated"),
            }
        };
        let rested = Duration::from_secs(1);
        assert_eq!(request(|_| false, false, rested), RedrawRequest::Wait);
        let due = RedrawRequest::At(start + rested + spinner::SPINNER_DELAY);
        assert_eq!(request(|_| true, false, rested), due);
        let spinning = request(|_| true, false, 2 * rested);
        let next = spinner::next_redraw(start + rested, start + 2 * rested);
        assert_eq!(spinning, RedrawRequest::At(next));
        assert_eq!(request(|_| true, true, 2 * rested), RedrawRequest::Wait);
        assert_eq!(
            request(|i| i == 299, false, 3 * rested),
            RedrawRequest::Wait
        );
        assert_eq!(request(|_| false, false, 3 * rested), RedrawRequest::Wait);
    }

    #[test]
    fn spinners_stay_on_their_tiles_during_a_slide_and_change_no_other_pixel() {
        use iced::advanced::renderer::Headless;
        use iced_runtime::user_interface::{Cache, UserInterface};
        const TILE: [u8; 4] = [255; 4];
        let start = Instant::now();
        let (files, sizes) = (files(0..300), sizes(300));
        // Frames at rest, right after the window got narrower, and at rest again.
        let frames = [(0, 1000), (400, 1000), (500, 700), (560, 700), (900, 700)];
        let drawn = |loading: fn(usize) -> bool| {
            let mut renderer = renderer();
            let mut cache = Cache::new();
            frames.map(|(after, width)| {
                let page = gallery(Contents {
                    loading: Box::new(loading),
                    files: files.clone(),
                    sizes: sizes.clone(),
                    ..contents(300, true)
                });
                let size = Size::new(width as f32, 600.0);
                let mut ui =
                    UserInterface::build(page, size, std::mem::take(&mut cache), &mut renderer);
                let now = start + Duration::from_millis(after);
                let _ = ui.update(
                    &[Event::Window(window::Event::RedrawRequested(now))],
                    mouse::Cursor::Unavailable,
                    &mut renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut Vec::new(),
                );
                let style = renderer::Style::default();
                ui.draw(
                    &mut renderer,
                    &Theme::Dark,
                    &style,
                    mouse::Cursor::Unavailable,
                );
                cache = ui.into_cache();
                renderer.screenshot(Size::new(width, 600), 1.0, Color::BLACK)
            })
        };
        let (plain, spinning) = (drawn(|_| false), drawn(|_| true));
        let mut changed = Vec::new();
        for (plain, spinning) in plain.iter().zip(&spinning) {
            let pixels = plain.chunks(4).zip(spinning.chunks(4)).enumerate();
            let pixels: Vec<_> = pixels.filter(|(_, (a, b))| a != b).collect();
            assert!(pixels.iter().all(|(_, (plain, _))| *plain == TILE));
            changed.push(pixels.into_iter().map(|(at, _)| at).collect::<Vec<_>>());
        }
        assert!(changed[0].is_empty());
        assert!(changed[1..].iter().all(|pixels| !pixels.is_empty()));
        // The slide really was under way.
        assert_ne!(plain[2], plain[3]);
        assert_ne!(plain[3], plain[4]);
    }

    fn renderer() -> Renderer {
        use iced::advanced::renderer::Headless;
        let renderer = <Renderer as Headless>::new(Font::DEFAULT, 16.0.into(), Some("tiny-skia"));
        iced::futures::executor::block_on(renderer).unwrap()
    }

    /// The photos in view after `scroll`, with the sizes further down arriving
    /// before the next frame or not at all.
    fn view_after(scroll: &[(Event, Point)], sizes_arrive: bool) -> Vec<Visible> {
        use iced_runtime::user_interface::{Cache, UserInterface};
        let mut renderer = renderer();
        let files = files(0..300);
        let known = |count: usize| -> Sizes {
            let all = sizes(300);
            let sizes = all.iter().enumerate();
            sizes
                .map(|(index, size)| size.filter(|_| index < count))
                .collect()
        };
        let some = known(100);
        let later = if sizes_arrive {
            known(300)
        } else {
            some.clone()
        };
        let frame = [(redraw(), Point::ORIGIN)];
        let mut told = Vec::new();
        let mut cache = Cache::new();
        for (sizes, events) in [(&some, &frame[..]), (&some, scroll), (&later, &frame)] {
            let size = Size::new(1024.0, 768.0);
            let page = gallery(Contents {
                files: files.clone(),
                sizes: sizes.clone(),
                ..contents(300, true)
            });
            let mut ui = UserInterface::build(page, size, cache, &mut renderer);
            for (event, at) in events {
                let _ = ui.update(
                    std::slice::from_ref(event),
                    mouse::Cursor::Available(*at),
                    &mut renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut told,
                );
            }
            cache = ui.into_cache();
        }
        let mut views = told.into_iter().filter_map(|told| match told {
            Told::View(tiles, _) => Some(tiles),
            _ => None,
        });
        views.next_back().unwrap()
    }

    #[test]
    fn sizes_that_arrive_right_after_scrolling_do_not_undo_it() {
        let inside = Point::new(200.0, 200.0);
        let page_down = iced_test::simulator::press_key(Named::PageDown, None);
        let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: -900.0 };
        let bar = |y| Point::new(1024.0 - GAP / 2.0, y);
        let position = bar(60.0);
        let ways: [(&str, &[(Event, Point)]); 3] = [
            ("Page Down", &[(page_down, inside)]),
            (
                "the wheel",
                &[(mouse(mouse::Event::WheelScrolled { delta }), inside)],
            ),
            (
                "the scrollbar",
                &[
                    (mouse(PRESS), bar(5.0)),
                    (mouse(mouse::Event::CursorMoved { position }), position),
                ],
            ),
        ];
        let mut undone = Vec::new();
        for (way, scroll) in ways {
            let wanted = view_after(scroll, false);
            assert!(wanted.iter().all(|tile| tile.index > 0), "{way}");
            if view_after(scroll, true) != wanted {
                undone.push(way);
            }
        }
        assert!(undone.is_empty(), "undone after {undone:?}");
    }

    #[test]
    fn a_badge_needs_room_for_itself() {
        use iced::advanced::renderer::Headless;
        let short = Badge::video(None);
        let long = Badge::video(Some(Duration::from_secs(3725)));
        assert_eq!(long.label, "1:02:05");
        assert!(long.width() > short.width() + long.label_width);
        let is_drawn = |badge: &Badge, size: Size| {
            let mut renderer = renderer();
            let whole = Rectangle::with_size(Size::new(200.0, 100.0));
            renderer.reset(whole);
            badge.draw(&mut renderer, Rectangle::with_size(size), whole);
            let pixels = renderer.screenshot(Size::new(200, 100), 1.0, Color::WHITE);
            pixels.chunks(4).any(|pixel| pixel[..3] != [255; 3])
        };
        let (width, height) = (
            long.width() + 2.0 * BADGE_MARGIN,
            BADGE_HEIGHT + 2.0 * BADGE_MARGIN,
        );
        assert!(is_drawn(&long, Size::new(width, height)));
        assert!(!is_drawn(&long, Size::new(width - 1.0, height)));
        assert!(!is_drawn(&long, Size::new(width, height - 1.0)));
    }

    #[test]
    fn the_wheel_and_the_scrollbar_show_other_photos() {
        const HEIGHT: f32 = 768.0;
        let last = |ui: iced_test::Simulator<'_, Told>| {
            let views = ui.into_messages().filter_map(|told| match told {
                Told::View(tiles, _) => tiles.iter().map(|tile| tile.index).max(),
                _ => None,
            });
            views.last().unwrap()
        };
        let open = || iced_test::simulator(gallery(contents(300, true)));
        let mut ui = open();
        let _ = ui.simulate([redraw()]);
        let first_view = last(ui);

        let mut ui = open();
        ui.point_at(Point::new(200.0, 200.0));
        let delta = mouse::ScrollDelta::Pixels { x: 0.0, y: -HEIGHT };
        let wheel = mouse::Event::WheelScrolled { delta };
        let statuses = ui.simulate([redraw(), mouse(wheel), redraw()]);
        // Nothing behind the gallery may react to it too.
        assert_eq!(statuses[1], iced::event::Status::Captured);
        let wheeled = last(ui);
        assert!(wheeled > first_view && wheeled < 299);

        let mut ui = open();
        let bar = 1024.0 - GAP / 2.0;
        ui.point_at(Point::new(bar, 5.0));
        let _ = ui.simulate([redraw(), mouse(PRESS)]);
        let end = Point::new(bar, HEIGHT);
        ui.point_at(end);
        let moved = mouse::Event::CursorMoved { position: end };
        let _ = ui.simulate([mouse(moved), mouse(RELEASE), redraw()]);
        assert_eq!(last(ui), 299);
    }
}
