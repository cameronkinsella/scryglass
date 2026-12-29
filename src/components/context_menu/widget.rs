//! Context menu widget: right-click menu on the image area.
//!
//! Renders a floating panel at the cursor position with options:
//! toolbar toggle, copy image/path/filename, open in a new window, open
//! location, properties.
//! On a thumbnail it starts with a header naming the file.

use iced::widget::{button, column, container, opaque, row, rule, toggler};
use iced::{Element, Length, Padding, Point, Size, Theme};

use super::Action;
use super::header::{self, Details};
use crate::app::target::Target;
use crate::app::{ContextMenuMessage, Message, ModalMessage};
use crate::i18n::{fl, font};
use crate::ui::{fit_labels, text, theme};

const MIN_WIDTH: f32 = 220.0;
const LABEL_SIZE: f32 = 13.0;
/// Around an item's label: padding, the icon slot, and its gap. The toolbar
/// switch and its own gap take slightly more.
const ITEM_EXTRA: f32 = 24.0 + 20.0 + 6.0;
const TOGGLE_EXTRA: f32 = 24.0 + 28.0 + 7.0;
/// Height of one item or the toggler row (content plus padding); they all
/// render the same, so the panel height is a function of the row count.
const ROW_HEIGHT: f32 = 28.0;
const RULE_HEIGHT: f32 = 1.0;
const PANEL_PADDING: f32 = 2.0;

/// Wide enough for every label, shown or not, so the menu keeps one width.
fn entries_width() -> f32 {
    let items = [
        fl!("context-copy-image"),
        fl!("context-copy-file"),
        fl!("context-copy-path"),
        fl!("context-copy-filename"),
        fl!("context-new-window"),
        fl!("context-open-folder"),
        fl!("context-open-location"),
        fl!("context-properties"),
        fl!("context-rename"),
        fl!("context-delete"),
    ];
    let toolbar = fit_labels(
        MIN_WIDTH,
        TOGGLE_EXTRA,
        LABEL_SIZE,
        [fl!("context-toolbar")],
    );
    fit_labels(toolbar, ITEM_EXTRA, LABEL_SIZE, items)
}

/// The panel's size for the current item set. The height must match what
/// renders so flip placement anchors the cursor to a corner without a gap, and
/// it grows when the header or the editing actions (rename, delete) are shown.
pub fn menu_size(can_modify: bool, in_favorites: bool, has_header: bool) -> Size {
    // toggler + 4 copy + 3 opening rows and 2 separator rules. Editing adds a
    // third rule plus the rename and delete rows, browsing favorites a fourth
    // opening row.
    let rows = if can_modify { 10.0 } else { 8.0 } + if in_favorites { 1.0 } else { 0.0 };
    let rules = if can_modify { 3.0 } else { 2.0 };
    let header = if has_header {
        header::HEIGHT + RULE_HEIGHT
    } else {
        0.0
    };
    Size::new(
        2.0 * PANEL_PADDING + entries_width(),
        2.0 * PANEL_PADDING + header + rows * ROW_HEIGHT + rules * RULE_HEIGHT,
    )
}

/// Place the menu so the cursor stays on one of its corners, like a native
/// menu: it opens down and to the right of `pos`, but flips to the other side
/// of the cursor on whichever axis would overflow `bounds`. If the menu is
/// larger than `bounds` on an axis, it pins to that edge instead.
pub fn flip_menu_pos(pos: Point, menu_size: Size, bounds: Size) -> Point {
    let x = if pos.x + menu_size.width <= bounds.width {
        pos.x
    } else {
        pos.x - menu_size.width
    };
    let y = if pos.y + menu_size.height <= bounds.height {
        pos.y
    } else {
        pos.y - menu_size.height
    };
    Point::new(
        x.min(bounds.width - menu_size.width).max(0.0),
        y.min(bounds.height - menu_size.height).max(0.0),
    )
}

/// Render the context menu for `target`, headed by `details` if there are any.
/// `pos` is relative to the overlay origin.
pub fn context_menu<'a>(
    pos: iced::Point,
    show_toolbar: bool,
    can_modify: bool,
    in_favorites: bool,
    target: &Target,
    details: Option<Details>,
    theme: &Theme,
) -> Element<'a, Message> {
    use crate::ui::icons;

    let item = |icon_fn: fn() -> iced::widget::Text<'a>,
                label: String,
                msg: Message|
     -> Element<'a, Message> {
        let content = row![
            icon_fn().size(14).width(Length::Fixed(20.0)),
            text(label).size(13),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center);

        button(content)
            .on_press(msg)
            .padding([5, 12])
            .width(Length::Fill)
            .style(theme::menu_item)
            .into()
    };

    let run = |action| Message::ContextMenu(ContextMenuMessage::Run(action, target.clone()));

    let toolbar_toggle: Element<'a, Message> = toggler(show_toolbar)
        .label(fl!("context-toolbar"))
        .on_toggle(|_| Message::ContextMenu(ContextMenuMessage::ToggleToolbar))
        .size(14)
        .text_size(13)
        .font(font())
        .into();

    let toolbar_row = container(toolbar_toggle).padding([4, 12]);

    let width = entries_width();
    let mut entries = column![].width(width);
    if let Some(details) = details {
        entries = entries
            .push(header::header(target, &details, width, theme))
            .push(rule::horizontal(1));
    }
    entries = entries.extend([
        toolbar_row.into(),
        rule::horizontal(1).into(),
        item(
            icons::image,
            fl!("context-copy-image"),
            run(Action::CopyImage),
        ),
        item(
            icons::file_earmark,
            fl!("context-copy-file"),
            run(Action::CopyFile),
        ),
        item(
            icons::clipboard,
            fl!("context-copy-path"),
            run(Action::CopyPath),
        ),
        item(
            icons::file_earmark,
            fl!("context-copy-filename"),
            run(Action::CopyName),
        ),
        rule::horizontal(1).into(),
        item(
            icons::window_plus,
            fl!("context-new-window"),
            run(Action::OpenNewWindow),
        ),
    ]);
    if in_favorites {
        entries = entries.push(item(
            icons::images,
            fl!("context-open-folder"),
            run(Action::OpenFolder),
        ));
    }
    entries = entries.extend([
        item(
            icons::folder,
            fl!("context-open-location"),
            run(Action::OpenLocation),
        ),
        item(
            icons::info_circle,
            fl!("context-properties"),
            run(Action::Properties),
        ),
    ]);

    // File modification, hidden entirely in read-only mode or archives.
    if can_modify {
        entries = entries
            .push(rule::horizontal(1))
            .push(item(
                icons::pencil_square,
                fl!("context-rename"),
                Message::Modal(ModalMessage::Rename(target.clone())),
            ))
            .push(item(
                icons::trash,
                fl!("context-delete"),
                Message::Modal(ModalMessage::Delete(target.clone())),
            ));
    }

    let panel = container(entries)
        .padding(Padding::from(2))
        .style(theme::panel);

    // Opaque, so a click on the menu can't reach a thumbnail under it.
    container(opaque(panel))
        .padding(Padding {
            top: pos.y,
            right: 0.0,
            bottom: 0.0,
            left: pos.x,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDS: Size = Size {
        width: 800.0,
        height: 600.0,
    };
    const MENU: Size = Size {
        width: 200.0,
        height: 150.0,
    };

    #[test]
    fn keeps_interior_position_unchanged() {
        let pos = Point::new(100.0, 100.0);
        assert_eq!(flip_menu_pos(pos, MENU, BOUNDS), pos);
    }

    #[test]
    fn opens_left_at_the_right_edge() {
        // The menu's right edge anchors to the cursor: 550 + 200 = 750.
        let pos = Point::new(750.0, 100.0);
        assert_eq!(flip_menu_pos(pos, MENU, BOUNDS), Point::new(550.0, 100.0));
    }

    #[test]
    fn opens_up_at_the_bottom_edge() {
        // The menu's bottom edge anchors to the cursor: 430 + 150 = 580.
        let pos = Point::new(100.0, 580.0);
        assert_eq!(flip_menu_pos(pos, MENU, BOUNDS), Point::new(100.0, 430.0));
    }

    #[test]
    fn flips_both_axes_in_the_corner() {
        let pos = Point::new(799.0, 599.0);
        let placed = flip_menu_pos(pos, MENU, BOUNDS);
        assert_eq!(placed, Point::new(599.0, 449.0));
        // The cursor lands exactly on the menu's bottom-right corner.
        assert_eq!(
            Point::new(placed.x + MENU.width, placed.y + MENU.height),
            pos
        );
    }

    #[test]
    fn pins_to_origin_when_menu_exceeds_bounds() {
        let tiny = Size {
            width: 100.0,
            height: 80.0,
        };
        let pos = Point::new(50.0, 50.0);
        assert_eq!(flip_menu_pos(pos, MENU, tiny), Point::new(0.0, 0.0));
    }

    #[test]
    fn menu_size_grows_with_editing_actions() {
        // The rename/delete rows make the editable menu taller.
        assert!(menu_size(true, false, false).height > menu_size(false, false, false).height);
    }

    fn menu(can_modify: bool, details: Option<Details>) -> iced_test::Simulator<'static, Message> {
        menu_in(false, can_modify, details)
    }

    fn menu_in(
        favorites: bool,
        can_modify: bool,
        details: Option<Details>,
    ) -> iced_test::Simulator<'static, Message> {
        let target = Target::thumbnail(crate::media::pipeline::Source::Fs, "b.png".into());
        let pos = Point::new(0.0, 0.0);
        iced_test::simulator(context_menu(
            pos,
            true,
            can_modify,
            favorites,
            &target,
            details,
            &theme::dark(),
        ))
    }

    #[test]
    fn lists_the_copy_and_location_actions() {
        let mut ui = menu(false, None);
        assert!(ui.find("Copy image").is_ok());
        assert!(ui.find("Copy file path").is_ok());
        assert!(ui.find("Open image location").is_ok());
        assert!(ui.find("Image properties").is_ok());
    }

    #[test]
    fn shows_modify_actions_only_when_allowed() {
        let mut with = menu(true, None);
        assert!(with.find("Rename").is_ok());
        assert!(with.find("Delete").is_ok());
        assert!(menu(false, None).find("Rename").is_err());
    }

    #[test]
    fn offers_the_folder_only_in_favorites() {
        assert!(menu_in(true, false, None).find("Open folder").is_ok());
        assert!(menu_in(false, false, None).find("Open folder").is_err());
    }

    #[test]
    fn the_header_shows_only_when_given_details() {
        assert!(menu(true, Some(Details::default())).find("b.png").is_ok());
        assert!(menu(true, None).find("b.png").is_err());
    }

    #[test]
    fn the_size_matches_what_is_drawn() {
        let header = Some(Details::default());
        for (favorites, can_modify, details) in [
            (false, true, header),
            (false, false, None),
            (true, false, None),
        ] {
            let size = menu_size(can_modify, favorites, details.is_some());
            let last = if can_modify {
                "Delete"
            } else {
                "Image properties"
            };
            let bounds = menu_in(favorites, can_modify, details)
                .find(last)
                .unwrap()
                .bounds();
            let row_end = bounds.y + bounds.height + (ROW_HEIGHT - bounds.height) / 2.0;
            // The toolbar row is slightly shorter than the others.
            assert!(
                (row_end + PANEL_PADDING - size.height).abs() < 3.0,
                "{row_end} {bounds:?} {size:?}"
            );
        }
    }

    #[test]
    fn items_carry_their_file() {
        let mut ui = menu(true, None);
        for label in ["Copy image", "Open in new window", "Rename", "Delete"] {
            ui.click(label).unwrap();
        }
        let files: Vec<_> = ui
            .into_messages()
            .map(|message| match message {
                Message::ContextMenu(ContextMenuMessage::Run(_, target))
                | Message::Modal(ModalMessage::Rename(target) | ModalMessage::Delete(target)) => {
                    target.path
                }
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(files, [std::path::Path::new("b.png"); 4]);
    }
}
