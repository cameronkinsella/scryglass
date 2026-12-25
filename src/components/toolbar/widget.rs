//! Toolbar: "File", "Zoom", and "Layout" dropdown menus, styled to look
//! like a native menu bar.

use iced::widget::{button, column, container, mouse_area, row, rule, text, toggler};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{Message, OpenMessage, SettingsMessage, ToolbarMessage, ViewerMessage};
use crate::config::{SortKey, ZoomMode};
use crate::i18n::fl;
use crate::ui::{icons, theme};

/// Layout visibility state passed into dropdown rendering.
#[derive(Debug, Clone, Copy)]
pub struct LayoutVisibility {
    pub show_filmstrip: bool,
    pub show_slider: bool,
    pub show_footer: bool,
    pub show_info: bool,
    pub show_checkerboard: bool,
}

/// Shared sort preferences and this folder's detected Explorer state.
#[derive(Debug, Clone, Copy, Default)]
pub struct SortState {
    pub key: SortKey,
    pub descending: bool,
    #[cfg(windows)]
    pub explorer_enabled: bool,
    pub explorer_active: bool,
}

/// Which toolbar dropdown is currently open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMenu {
    File,
    Zoom,
    Sort,
    Layout,
}

/// Render just the menu bar row (always visible at the top).
pub fn menu_bar<'a>(open_menu: Option<OpenMenu>) -> Element<'a, Message> {
    let tab = |label: String, menu: OpenMenu, msg: Message| {
        button(text(label).size(13))
            .on_press(msg)
            .padding([4, 10])
            .style(if open_menu == Some(menu) {
                theme::menu_tab_active
            } else {
                theme::menu_tab
            })
    };

    let bar = row![
        tab(
            fl!("menu-file"),
            OpenMenu::File,
            Message::Toolbar(ToolbarMessage::ToggleFileMenu),
        ),
        tab(
            fl!("menu-zoom"),
            OpenMenu::Zoom,
            Message::Toolbar(ToolbarMessage::ToggleZoomMenu),
        ),
        tab(
            fl!("menu-sort"),
            OpenMenu::Sort,
            Message::Toolbar(ToolbarMessage::ToggleSortMenu),
        ),
        tab(
            fl!("menu-layout"),
            OpenMenu::Layout,
            Message::Toolbar(ToolbarMessage::ToggleLayoutMenu),
        ),
    ]
    .padding([2, 4]);

    container(bar)
        .width(Length::Fill)
        .style(theme::surface)
        .into()
}

/// Render the dropdown panel if a menu is open.
/// This is meant to be layered ON TOP of the content via a `Stack`.
///
/// Returns `None` if no menu is open.
pub fn dropdown<'a>(
    open_menu: Option<OpenMenu>,
    current_zoom_mode: ZoomMode,
    layout_vis: LayoutVisibility,
    light_theme: bool,
    nearest_neighbor: bool,
    sort: SortState,
) -> Option<Element<'a, Message>> {
    let open = open_menu?;
    #[cfg(windows)]
    let explorer_active = sort.explorer_enabled && sort.explorer_active;
    #[cfg(not(windows))]
    let explorer_active = sort.explorer_active;

    let keep_open = |panel: Element<'a, Message>| -> Element<'a, Message> {
        mouse_area(panel)
            .on_press(Message::Toolbar(ToolbarMessage::KeepMenuOpen))
            .into()
    };

    // A plain action item: label only, aligned with checkable items.
    let item = |label: String, msg: Message| {
        button(text(label).size(13))
            .on_press(msg)
            .padding([6, 12])
            .width(Length::Fill)
            .style(theme::menu_item)
    };

    // A checkable item: a fixed-width checkmark slot keeps labels aligned
    // whether or not the entry is selected.
    let checkable = |label: String, selected: bool, msg: Message| {
        let check = icons::check_lg()
            .size(12)
            .width(Length::Fixed(18.0))
            .style(theme::check_indicator(selected));
        let content = row![check, text(label).size(13)]
            .spacing(4)
            .align_y(Alignment::Center);
        button(content)
            .on_press(msg)
            .padding([6, 12])
            .width(Length::Fill)
            .style(theme::menu_item)
    };

    match open {
        OpenMenu::File => {
            let panel = container(
                column![
                    item(fl!("file-open"), Message::Open(OpenMessage::OpenFile)),
                    item(fl!("file-close"), Message::Open(OpenMessage::CloseFile)),
                    rule::horizontal(1),
                    item(
                        fl!("file-settings"),
                        Message::Settings(SettingsMessage::Open)
                    ),
                    rule::horizontal(1),
                    item(fl!("file-quit"), Message::Open(OpenMessage::Quit)),
                ]
                .width(160),
            )
            .padding(Padding::from(4))
            .style(theme::panel);

            let positioned = container(keep_open(panel.into())).padding(Padding {
                top: 2.0,
                right: 0.0,
                bottom: 0.0,
                left: 6.0,
            });

            Some(positioned.into())
        }
        OpenMenu::Zoom => {
            let mut items: Vec<Element<'a, Message>> = Vec::new();
            for &mode in ZoomMode::ALL {
                items.push(
                    checkable(
                        mode.label(),
                        mode == current_zoom_mode,
                        Message::Toolbar(ToolbarMessage::SetZoomMode(mode)),
                    )
                    .into(),
                );
            }
            items.push(rule::horizontal(1).into());
            items.push(
                checkable(
                    fl!("zoom-nearest-neighbor"),
                    nearest_neighbor,
                    Message::Toolbar(ToolbarMessage::ToggleNearestNeighbor),
                )
                .into(),
            );

            let panel = container(column(items).spacing(1).width(200))
                .padding(Padding::from(4))
                .style(theme::panel);

            let positioned = container(keep_open(panel.into())).padding(Padding {
                top: 2.0,
                right: 0.0,
                bottom: 0.0,
                left: 52.0,
            });

            Some(positioned.into())
        }
        OpenMenu::Sort => {
            let mut items: Vec<Element<'a, Message>> = Vec::new();
            for &key in SortKey::ALL {
                items.push(
                    checkable(
                        key.label(),
                        key == sort.key,
                        Message::Toolbar(ToolbarMessage::SetSortKey(key)),
                    )
                    .on_press_maybe(
                        (!explorer_active)
                            .then_some(Message::Toolbar(ToolbarMessage::SetSortKey(key))),
                    )
                    .into(),
                );
            }
            items.push(rule::horizontal(1).into());
            items.push(
                checkable(
                    fl!("sort-descending"),
                    sort.descending,
                    Message::Toolbar(ToolbarMessage::ToggleSortDirection),
                )
                .on_press_maybe(
                    (!explorer_active)
                        .then_some(Message::Toolbar(ToolbarMessage::ToggleSortDirection)),
                )
                .into(),
            );

            #[cfg(windows)]
            {
                items.push(rule::horizontal(1).into());
                items.push(
                    checkable(
                        fl!("sort-explorer"),
                        sort.explorer_enabled,
                        Message::Toolbar(ToolbarMessage::ToggleExplorerSort),
                    )
                    .into(),
                );
            }

            let width = if cfg!(windows) { 210 } else { 180 };
            let panel = container(column(items).spacing(1).width(width))
                .padding(Padding::from(4))
                .style(theme::panel);

            let positioned = container(keep_open(panel.into())).padding(Padding {
                top: 2.0,
                right: 0.0,
                bottom: 0.0,
                left: 100.0,
            });

            Some(positioned.into())
        }
        OpenMenu::Layout => {
            let toggle = |label: String, active: bool, msg: fn(bool) -> Message| {
                toggler(active)
                    .label(label)
                    .on_toggle(msg)
                    .size(16)
                    .text_size(13)
            };

            let panel = container(
                column![
                    toggle(fl!("layout-filmstrip"), layout_vis.show_filmstrip, |_| {
                        Message::Toolbar(ToolbarMessage::ToggleFilmstrip)
                    }),
                    toggle(fl!("layout-slider"), layout_vis.show_slider, |_| {
                        Message::Toolbar(ToolbarMessage::ToggleSlider)
                    }),
                    toggle(fl!("layout-footer"), layout_vis.show_footer, |_| {
                        Message::Toolbar(ToolbarMessage::ToggleFooter)
                    }),
                    toggle(fl!("layout-info-panel"), layout_vis.show_info, |_| {
                        Message::Viewer(ViewerMessage::ToggleInfo)
                    }),
                    toggle(
                        fl!("layout-checkerboard"),
                        layout_vis.show_checkerboard,
                        |_| { Message::Viewer(ViewerMessage::ToggleCheckerboard) }
                    ),
                    toggle(fl!("layout-light-theme"), light_theme, |_| {
                        Message::Toolbar(ToolbarMessage::ToggleTheme)
                    }),
                ]
                .spacing(6)
                .padding([6, 12])
                .width(180),
            )
            .style(theme::panel);

            // Position under the "Layout" tab.
            let positioned = container(keep_open(panel.into())).padding(Padding {
                top: 2.0,
                right: 0.0,
                bottom: 0.0,
                left: 144.0,
            });

            Some(positioned.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ZoomMode;
    use iced_test::simulator;

    fn vis() -> LayoutVisibility {
        LayoutVisibility {
            show_filmstrip: true,
            show_slider: true,
            show_footer: true,
            show_info: false,
            show_checkerboard: false,
        }
    }

    fn open(menu: OpenMenu) -> Element<'static, Message> {
        dropdown(
            Some(menu),
            ZoomMode::Auto,
            vis(),
            false,
            false,
            SortState {
                descending: true,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn menu_bar_shows_every_tab() {
        let mut ui = simulator(menu_bar(None));
        for tab in ["File", "Zoom", "Sort", "Layout"] {
            assert!(ui.find(tab).is_ok(), "missing tab: {tab}");
        }
    }

    #[test]
    fn no_dropdown_without_an_open_menu() {
        assert!(
            dropdown(
                None,
                ZoomMode::Auto,
                vis(),
                false,
                false,
                SortState::default()
            )
            .is_none()
        );
    }

    #[test]
    fn file_dropdown_lists_its_actions() {
        let mut ui = simulator(open(OpenMenu::File));
        assert!(ui.find("Open…").is_ok());
        assert!(ui.find("Settings…").is_ok());
        assert!(ui.find("Quit").is_ok());
    }

    #[test]
    fn zoom_dropdown_offers_nearest_neighbor() {
        let mut ui = simulator(open(OpenMenu::Zoom));
        assert!(ui.find("Nearest-neighbor zoom").is_ok());
    }

    #[test]
    fn sort_dropdown_offers_descending() {
        let mut ui = simulator(open(OpenMenu::Sort));
        assert!(ui.find("Descending").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn detected_explorer_order_disables_manual_items_but_not_the_toggle() {
        for detected in [false, true] {
            let mut ui = simulator(
                dropdown(
                    Some(OpenMenu::Sort),
                    ZoomMode::Auto,
                    vis(),
                    false,
                    false,
                    SortState {
                        explorer_enabled: true,
                        explorer_active: detected,
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
            ui.click("Size").unwrap();
            ui.click("Descending").unwrap();
            ui.click("File Explorer sort order").unwrap();
            let messages: Vec<_> = ui.into_messages().collect();
            assert_eq!(
                messages
                    .iter()
                    .any(|m| matches!(m, Message::Toolbar(ToolbarMessage::SetSortKey(_)))),
                !detected
            );
            assert_eq!(
                messages
                    .iter()
                    .any(|m| matches!(m, Message::Toolbar(ToolbarMessage::ToggleSortDirection))),
                !detected
            );
            assert!(
                messages
                    .iter()
                    .any(|m| matches!(m, Message::Toolbar(ToolbarMessage::ToggleExplorerSort)))
            );
        }
    }

    #[test]
    fn layout_dropdown_builds() {
        assert!(
            dropdown(
                Some(OpenMenu::Layout),
                ZoomMode::Auto,
                vis(),
                true,
                false,
                SortState::default()
            )
            .is_some()
        );
    }
}
