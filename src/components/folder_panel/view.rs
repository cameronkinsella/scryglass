//! Draws the panel and the toolbar button that opens it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::border;
use iced::widget::text::Wrapping;
use iced::widget::{
    Id, button, center, column, container, mouse_area, opaque, row, rule, scrollable, stack,
    text_input, tooltip,
};
use iced::{Alignment, Element, Length, Padding, padding, window};

use super::panel::{Listing, Panel, ROW_GAP, ROW_HEIGHT, ROW_STEP, rows_height};
use super::{Container, Key, Message, display_name, is_enabled, open_container, places};
use crate::app::{Message as AppMessage, Shared, TOOLBAR_HEIGHT, Window};
use crate::components::{empty, toolbar};
use crate::i18n::{fl, font};
use crate::paths::same_path;
use crate::ui::spinner::spinner_sized;
use crate::ui::{icons, text, text_width, theme};

const WIDTH: f32 = 480.0;
/// Rows shown before the list scrolls.
const ROWS: usize = 8;
/// Kept free above and below the panel.
const MARGIN: f32 = 18.0;
/// Kept free at each side of the panel in a narrow window.
const SIDE_MARGIN: f32 = 8.0;
const FILTER_HEIGHT: f32 = 34.0;
const HEADER_HEIGHT: f32 = 36.0;
const KEYS_HEIGHT: f32 = 32.0;
/// Everything in the panel but its list: the paddings around the filter and
/// under the list, the line above the keys, and the frame.
const AROUND_LIST: f32 = 12.0 + FILTER_HEIGHT + HEADER_HEIGHT + 4.0 + 1.0 + KEYS_HEIGHT + 2.0;
const ROW_SIZE: f32 = 14.0;
const SMALL_SIZE: f32 = 13.0;
const GAP: f32 = 10.0;

const ELLIPSIS: &str = "…";
/// At each side of a folder in the path.
const CRUMB_PADDING: f32 = 6.0;
const CHEVRON_WIDTH: f32 = 10.0;
/// At each side of the label on the button that opens the listed folder.
const OPEN_PADDING: f32 = 8.0;

const SPINNER_SIZE: f32 = 18.0;

const KEYS_GAP: f32 = 18.0;
const KEYS_PADDING: f32 = 14.0;

const NAME_MAX_WIDTH: f32 = 240.0;
/// Around the name on the toolbar button: padding, both icons, and gaps.
const BUTTON_EXTRA: f32 = 2.0 * 10.0 + 13.0 + 11.0 + 2.0 * 7.0;
const TIP_DELAY: Duration = Duration::from_millis(500);

pub(super) fn list_id(window: window::Id) -> Id {
    Id::from(format!("folder-panel-{window:?}"))
}

/// The most the list can be tall in this window.
pub(super) fn list_height(win: &Window, shared: &Shared) -> f32 {
    let toolbar = if !win.fullscreen && shared.config.standard.chrome.toolbar {
        TOOLBAR_HEIGHT
    } else {
        0.0
    };
    let free = win.window_size.height - toolbar - 2.0 * MARGIN - AROUND_LIST;
    free.clamp(ROW_HEIGHT, rows_height(ROWS))
}

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let Some(panel) = win.folder_panel.open.as_deref() else {
        return empty();
    };
    let shown = win.viewer().and_then(open_container);
    let width = WIDTH.min(win.window_size.width - 2.0 * SIDE_MARGIN);
    let header = header(panel, shown.as_ref(), width);
    let list = list(panel, win.id, shown, width, list_height(win, shared));
    let content = column![
        filter(&panel.filter),
        header,
        list,
        rule::horizontal(1),
        keys(width - 2.0 - 2.0 * KEYS_PADDING),
    ];
    let card = container(content)
        .padding(1)
        .width(width)
        .style(theme::panel);
    let placed = container(opaque(card))
        .center_x(Length::Fill)
        .height(Length::Fill)
        .padding(padding::top(MARGIN));
    let backdrop = opaque(mouse_area(placed).on_press(Message::Key(Key::Close)));
    backdrop.map(AppMessage::FolderPanel)
}

fn filter<'a>(filter: &str) -> Element<'a, Message> {
    let input = text_input(&fl!("folder-panel-filter"), filter)
        .on_input(Message::Filter)
        .font(font())
        .size(ROW_SIZE)
        .padding(0)
        .style(theme::bare_input);
    let field = row![
        icons::search()
            .size(SMALL_SIZE)
            .style(theme::secondary_text),
        super::keys::keep_keyboard(input),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let field = container(field)
        .padding([0, 10])
        .center_y(FILTER_HEIGHT)
        .style(theme::field);
    container(field)
        .padding(Padding {
            top: 8.0,
            right: 8.0,
            bottom: 4.0,
            left: 8.0,
        })
        .into()
}

/// Where the listed folder is, how much of it the filter leaves, and a button
/// that opens it in place of what is `shown`.
fn header<'a>(panel: &Panel, shown: Option<&Container>, width: f32) -> Element<'a, Message> {
    /// Lines the path up with the rows below it.
    const LEFT: f32 = 14.0 - CRUMB_PADDING;
    const RIGHT: f32 = 14.0;

    let count = panel.is_filtered().then(|| {
        fl!(
            "folder-panel-count",
            shown = panel.rows.len().to_string(),
            total = panel.entries().len().to_string()
        )
    });
    let count_width = |count| GAP + text_width(count, SMALL_SIZE);
    let count_width = count.as_deref().map_or(0.0, count_width);

    let label = fl!("folder-panel-open");
    let open_width = GAP + text_width(&label, SMALL_SIZE) + 2.0 * OPEN_PADDING;
    let openable = panel.openable(shown);
    let press = openable.is_ok().then_some(Message::Key(Key::OpenListed));
    let open = button(line(label))
        .on_press_maybe(press)
        .padding([4.0, OPEN_PADDING])
        .style(button::secondary);
    let tip = openable.err();
    let open = with_tip(open, tip.unwrap_or_else(|| fl!("folder-panel-open-tip")));

    let crumb = |label: iced::widget::Text<'a>, dir: PathBuf| -> Element<'a, Message> {
        button(label)
            .on_press(Message::GoUpTo(dir))
            .padding([4.0, CRUMB_PADDING])
            .style(theme::icon_button)
            .into()
    };
    // Only Windows has a level above its drives.
    let drives = cfg!(windows).then(|| {
        let icon = icons::hdd().size(SMALL_SIZE).width(SMALL_SIZE);
        with_tip(crumb(icon, places::drives()), fl!("folder-panel-drives"))
    });
    let drives_width = if drives.is_some() {
        SMALL_SIZE + 2.0 * CRUMB_PADDING + CHEVRON_WIDTH
    } else {
        0.0
    };
    let room = width - 2.0 - LEFT - RIGHT - drives_width - count_width - open_width;
    let (parents, name) = crumbs(&panel.dir, room);
    let top = parents.first().unwrap_or(&panel.dir);
    let left_out = places::parent(top)
        .filter(|hidden| !places::is_drives(hidden))
        .map(|hidden| crumb(line(ELLIPSIS.to_owned()), hidden));
    let parents = parents
        .into_iter()
        .map(|parent| crumb(line(display_name(&parent)), parent));
    let above = drives.into_iter().chain(left_out).chain(parents);
    let above = above.flat_map(|crumb| {
        let chevron = icons::chevron_right()
            .size(CHEVRON_WIDTH)
            .width(CHEVRON_WIDTH)
            .style(theme::secondary_text);
        [crumb, chevron.into()]
    });
    let path = row(above)
        .push(container(line(name)).padding([0.0, CRUMB_PADDING]))
        .width(Length::Fill)
        .align_y(Alignment::Center);
    row![path]
        .push(count.map(|count| line(count).style(theme::secondary_text)))
        .push(open)
        .spacing(GAP)
        .padding(Padding {
            top: 0.0,
            right: RIGHT,
            bottom: 0.0,
            left: LEFT,
        })
        .height(HEADER_HEIGHT)
        .align_y(Alignment::Center)
        .into()
}

fn line<'a>(content: String) -> iced::widget::Text<'a> {
    text(content).size(SMALL_SIZE).wrapping(Wrapping::None)
}

/// The folders above `dir` and its name, without the topmost ones if they
/// don't fit in `width`. An ellipsis takes their place. The list of drives isn't
/// among them, because its icon is always there.
pub(super) fn crumbs(dir: &Path, width: f32) -> (Vec<PathBuf>, String) {
    let crumb = |label: &str| text_width(label, SMALL_SIZE) + 2.0 * CRUMB_PADDING;
    let parent_width = |parent: &Path| crumb(&display_name(parent)) + CHEVRON_WIDTH;
    let left_out = crumb(ELLIPSIS) + CHEVRON_WIDTH;

    let name_room = width - left_out - 2.0 * CRUMB_PADDING;
    let name = ellipsize(&display_name(dir), SMALL_SIZE, name_room);
    let mut room = width - crumb(&name);
    let parents = places::ancestors(dir).skip(1);
    let parents: Vec<_> = parents.filter(|dir| !places::is_drives(dir)).collect();
    if parents.iter().map(|dir| parent_width(dir)).sum::<f32>() > room {
        room -= left_out;
    }
    let mut fitting: Vec<_> = parents
        .into_iter()
        .take_while(|parent| {
            room -= parent_width(parent);
            room >= 0.0
        })
        .collect();
    fitting.reverse();
    (fitting, name)
}

/// `content`, cut short with an ellipsis if it is wider than `width`.
pub(super) fn ellipsize(content: &str, size: f32, width: f32) -> String {
    if text_width(content, size) <= width {
        return content.to_owned();
    }
    let cut = |end: usize| content[..end].trim_end().to_owned() + ELLIPSIS;
    let ends: Vec<usize> = content.char_indices().map(|(index, _)| index).collect();
    let fitting = ends.partition_point(|&end| text_width(&cut(end), size) <= width);
    cut(ends[fitting.saturating_sub(1)])
}

fn list<'a>(
    panel: &Panel,
    window: window::Id,
    shown: Option<Container>,
    width: f32,
    max_height: f32,
) -> Element<'a, Message> {
    let list: Element<'a, Message> = match &panel.listing {
        Listing::Reading { since, .. } => {
            let height = rows_height(panel.last_rows.max(1)).min(max_height);
            let server = places::server(&panel.dir);
            let connecting = server.map(|server| {
                text(fl!("folder-panel-connecting", server = server))
                    .size(ROW_SIZE)
                    .style(theme::secondary_text)
            });
            let progress = row![spinner_sized(*since, SPINNER_SIZE)]
                .push(connecting)
                .spacing(GAP)
                .align_y(Alignment::Center);
            center(progress).height(height).into()
        }
        Listing::Failed(reason) => {
            let reason = reason.as_str();
            note(match places::server(&panel.dir) {
                Some(server) => {
                    fl!("folder-panel-unreachable", server = server, reason = reason)
                }
                None => fl!("folder-panel-unreadable", reason = reason),
            })
        }
        Listing::Ready(contents) if contents.entries.is_empty() => note(fl!("folder-panel-empty")),
        Listing::Ready(_) if panel.rows.is_empty() => note(fl!("folder-panel-no-matches")),
        Listing::Ready(_) => {
            let visible = panel.visible_rows(max_height);
            // In place of the rows that aren't built.
            let around = Padding {
                top: visible.start as f32 * ROW_STEP,
                bottom: (panel.rows.len() - visible.end) as f32 * ROW_STEP,
                ..Padding::ZERO
            };
            let height = rows_height(panel.rows.len()).min(max_height);
            let rows = visible.filter_map(|index| entry_row(panel, index, shown.as_ref(), width));
            scrollable(column(rows).spacing(ROW_GAP).padding(around))
                .id(list_id(window))
                .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y))
                .spacing(4)
                .height(height)
                .into()
        }
    };
    container(list)
        .padding(Padding {
            top: 0.0,
            right: 4.0,
            bottom: 4.0,
            left: 4.0,
        })
        .into()
}

/// Shown where the list would be.
fn note<'a>(content: String) -> Element<'a, Message> {
    container(text(content).size(ROW_SIZE).style(theme::secondary_text))
        .padding([8, 10])
        .into()
}

fn entry_row<'a>(
    panel: &Panel,
    index: usize,
    shown: Option<&Container>,
    width: f32,
) -> Option<Element<'a, Message>> {
    const ICON_SIZE: f32 = 15.0;
    const ARROW_WIDTH: f32 = 34.0;
    const RADIUS: f32 = 4.0;
    /// The list's padding, the row's, and room for a scrollbar.
    const AROUND: f32 = 8.0 + 20.0 + 14.0;

    let entry = panel.entry(index)?;
    let icon = if entry.is_archive {
        icons::file_zip().style(theme::gold)
    } else {
        icons::folder().style(theme::secondary_text)
    };
    let is_shown = shown.is_some_and(|shown| same_path(shown.path(), panel.dir.join(&entry.name)));
    let tag = is_shown.then(|| fl!("folder-panel-open-now"));
    let tag_width = tag
        .as_ref()
        .map_or(0.0, |tag| text_width(tag, SMALL_SIZE) + GAP);
    // Picking a drive or a server already looks inside.
    let has_arrow = !entry.is_archive && !places::is_drives(&panel.dir);
    let arrow_width = if has_arrow { ARROW_WIDTH } else { 0.0 };
    let room = width - AROUND - ICON_SIZE - GAP - tag_width - arrow_width;
    let name = ellipsize(&display_name(Path::new(&entry.name)), ROW_SIZE, room);

    let label = row![
        icon.size(ICON_SIZE),
        text(name)
            .size(ROW_SIZE)
            .wrapping(Wrapping::None)
            .width(Length::Fill),
    ]
    .push(tag.map(|tag| line(tag).style(theme::secondary_text)))
    .spacing(GAP)
    .align_y(Alignment::Center)
    .height(Length::Fill);
    // A folder's two buttons meet with square corners.
    let corners = if !has_arrow {
        border::radius(RADIUS)
    } else {
        border::left(RADIUS)
    };
    let open = button(label)
        .on_press(Message::OpenRow(index))
        .padding([0, 10])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .style(theme::with_corners(theme::menu_tab, corners));
    let look_inside = has_arrow.then(|| {
        button(center(icons::chevron_right().size(SMALL_SIZE)))
            .on_press(Message::LookInside(index))
            .padding(0)
            .width(ARROW_WIDTH)
            .height(ROW_HEIGHT)
            .style(theme::with_corners(
                theme::icon_button,
                border::right(RADIUS),
            ))
    });
    let row = row![open].push(look_inside);
    let row = container(row).style(theme::list_row(panel.selected == Some(index)));
    Some(row.into())
}

/// What the keys do, without the last ones if they don't fit in `width`.
/// How wide they are depends on the language and the system's font.
pub(super) fn key_labels(width: f32) -> Vec<String> {
    let labels = [
        fl!("folder-panel-key-select"),
        fl!("folder-panel-key-inside"),
        fl!("folder-panel-key-up"),
        fl!("folder-panel-key-open"),
        fl!("folder-panel-key-close"),
    ];
    let mut room = width + KEYS_GAP;
    let fits = |label: &String| {
        room -= text_width(label, SMALL_SIZE) + KEYS_GAP;
        room >= 0.0
    };
    labels.into_iter().take_while(fits).collect()
}

fn keys<'a>(width: f32) -> Element<'a, Message> {
    let labels = key_labels(width)
        .into_iter()
        .map(|label| line(label).style(theme::secondary_text).into());
    row(labels)
        .spacing(KEYS_GAP)
        .padding([0.0, KEYS_PADDING])
        .height(KEYS_HEIGHT)
        .align_y(Alignment::Center)
        .into()
}

fn with_tip<'a, M: 'a>(content: impl Into<Element<'a, M>>, tip: String) -> Element<'a, M> {
    let tip = text(tip).size(SMALL_SIZE);
    tooltip(content, tip, tooltip::Position::Bottom)
        .delay(TIP_DELAY)
        .gap(4)
        .padding(6)
        .style(theme::panel)
        .into()
}

/// The toolbar with a button at its right end that names the open folder or
/// archive and opens the panel.
pub(crate) fn beside_menus<'a>(
    menus: Element<'a, AppMessage>,
    win: &Window,
    shared: &Shared,
) -> Element<'a, AppMessage> {
    if !is_enabled(shared) || !shared.config.standard.chrome.folder_button {
        return menus;
    }
    let Some(shown) = win.viewer().and_then(open_container) else {
        return menus;
    };
    let room = win.window_size.width - toolbar::menus_width() - GAP - BUTTON_EXTRA;
    let name = display_name(shown.path());
    let name = ellipsize(&name, SMALL_SIZE, room.min(NAME_MAX_WIDTH));
    let icon = match shown {
        Container::Folder(_) => icons::folder(),
        Container::Archive(_) => icons::file_zip(),
    };
    let label = row![
        icon.size(SMALL_SIZE),
        line(name),
        icons::chevron_down().size(11),
    ]
    .spacing(7)
    .height(Length::Fill)
    .align_y(Alignment::Center);
    let button = button(label)
        .on_press(AppMessage::FolderPanel(Message::Toggle))
        .padding([0, 10])
        .height(Length::Fill)
        .style(if win.folder_panel.is_open() {
            theme::menu_tab_active
        } else {
            theme::menu_tab
        });
    let button = with_tip(button, fl!("folder-panel-tip"));
    // Laid over the menus, whose height it must not add to.
    let end = container(button)
        .align_right(Length::Fill)
        .height(Length::Fill)
        .padding([2, 4]);
    stack![menus, end].into()
}

#[cfg(test)]
mod tests {
    use iced::time::Instant;
    use iced::window::RedrawRequest;

    use super::*;
    use crate::app::test_support::draw_at;

    #[test]
    fn it_spins_only_until_the_folder_has_been_read() {
        let (mut panel, _) = Panel::open("pics".into(), None, false);
        let spins = |panel: &Panel| {
            let list = list(panel, window::Id::unique(), None, WIDTH, 100.0);
            draw_at(list, Instant::now()).0 != RedrawRequest::Wait
        };
        assert!(spins(&panel));
        panel.listed(Path::new("pics"), Ok(Default::default()));
        assert!(!spins(&panel));
    }
}
