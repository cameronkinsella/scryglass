//! Toolbar: "File", "Zoom", and "Layout" dropdown menus, styled to look
//! like a native menu bar.

use iced::widget::{button, column, container, mouse_area, row, rule, toggler};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{
    Message, OpenMessage, SettingsMessage, TOOLBAR_HEIGHT, ToolbarMessage, ViewerMessage,
};
use crate::config::{SortKey, ZoomMode};
use crate::i18n::{fl, font};
use crate::ui::{fit_labels, icons, text, text_width, theme};

/// Layout visibility state passed into dropdown rendering.
#[derive(Debug, Clone, Copy)]
pub struct LayoutVisibility {
    pub show_filmstrip: bool,
    pub show_slider: bool,
    pub show_footer: bool,
    pub show_info: bool,
    pub show_checkerboard: bool,
    /// `None` leaves its toggle out.
    pub show_favorites_button: Option<bool>,
    /// `None` leaves its toggle out.
    pub show_folder_button: Option<bool>,
    /// `None` leaves its toggle out.
    pub show_gallery_button: Option<bool>,
    /// The gallery stands in for the image, so chrome that belongs to the image
    /// can't be toggled.
    pub gallery_open: bool,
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

const LABEL_SIZE: f32 = 13.0;
const TAB_PADDING: f32 = 10.0;
const BAR_PADDING: f32 = 4.0;
/// Around a menu item's label: 12 of padding on each side.
const ITEM_EXTRA: f32 = 24.0;
/// The same plus the checkmark slot and its gap.
const CHECKABLE_EXTRA: f32 = ITEM_EXTRA + 18.0 + 4.0;
/// The same plus the switch, twice its size of 16, and its gap of half that.
const TOGGLE_EXTRA: f32 = ITEM_EXTRA + 32.0 + 8.0;

impl OpenMenu {
    /// In menu bar order.
    const ALL: [OpenMenu; 4] = [
        OpenMenu::File,
        OpenMenu::Zoom,
        OpenMenu::Sort,
        OpenMenu::Layout,
    ];

    fn label(self) -> String {
        match self {
            OpenMenu::File => fl!("menu-file"),
            OpenMenu::Zoom => fl!("menu-zoom"),
            OpenMenu::Sort => fl!("menu-sort"),
            OpenMenu::Layout => fl!("menu-layout"),
        }
    }

    fn toggle(self) -> Message {
        Message::Toolbar(match self {
            OpenMenu::File => ToolbarMessage::ToggleFileMenu,
            OpenMenu::Zoom => ToolbarMessage::ToggleZoomMenu,
            OpenMenu::Sort => ToolbarMessage::ToggleSortMenu,
            OpenMenu::Layout => ToolbarMessage::ToggleLayoutMenu,
        })
    }

    fn tab_width(self) -> f32 {
        text_width(&self.label(), LABEL_SIZE) + 2.0 * TAB_PADDING
    }

    /// Where this menu's tab starts in the bar.
    fn tab_x(self) -> f32 {
        Self::ALL
            .into_iter()
            .take_while(|menu| *menu != self)
            .fold(BAR_PADDING, |x, menu| x + menu.tab_width())
    }
}

/// Render just the menu bar row (always visible at the top). `folder_button` gets
/// the room that everything else leaves free.
pub fn menu_bar<'a>(
    open_menu: Option<OpenMenu>,
    gallery_open: bool,
    gallery_button: Option<Element<'a, Message>>,
    folder_button: Option<Element<'a, Message>>,
    favorites_button: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tab = |menu: OpenMenu| {
        let enabled = menu != OpenMenu::Zoom || !gallery_open;
        let label = text(menu.label()).size(LABEL_SIZE);
        button(container(label).center_y(Length::Fill))
            .on_press_maybe(enabled.then(|| menu.toggle()))
            .padding([0.0, TAB_PADDING])
            .height(Length::Fill)
            // The width the dropdowns are positioned by.
            .width(Length::Fixed(menu.tab_width()))
            .style(if open_menu == Some(menu) {
                theme::menu_tab_active
            } else {
                theme::menu_tab
            })
            .into()
    };

    let bar = row(OpenMenu::ALL.into_iter().map(tab))
        .push(gallery_button)
        .push(
            container(folder_button)
                .align_right(Length::Fill)
                .height(Length::Fill),
        )
        .push(favorites_button)
        .padding([2.0, BAR_PADDING])
        // What is placed below the toolbar counts on this height.
        .height(TOOLBAR_HEIGHT);

    container(bar)
        .width(Length::Fill)
        .style(theme::surface)
        .into()
}

/// The entries of the Layout menu: label, whether it is on, and what pressing it
/// sends, if it can be pressed.
fn layout_toggles(
    layout_vis: &LayoutVisibility,
    light_theme: bool,
) -> Vec<(String, bool, Option<Message>)> {
    // What the gallery covers can't be toggled while it is open.
    let free = !layout_vis.gallery_open;
    let mut toggles = vec![
        (
            fl!("layout-filmstrip"),
            layout_vis.show_filmstrip,
            free.then_some(Message::Toolbar(ToolbarMessage::ToggleFilmstrip)),
        ),
        (
            fl!("layout-slider"),
            layout_vis.show_slider,
            free.then_some(Message::Toolbar(ToolbarMessage::ToggleSlider)),
        ),
        (
            fl!("layout-footer"),
            layout_vis.show_footer,
            Some(Message::Toolbar(ToolbarMessage::ToggleFooter)),
        ),
        (
            fl!("layout-info-panel"),
            layout_vis.show_info,
            free.then_some(Message::Viewer(ViewerMessage::ToggleInfo)),
        ),
        (
            fl!("layout-checkerboard"),
            layout_vis.show_checkerboard,
            Some(Message::Viewer(ViewerMessage::ToggleCheckerboard)),
        ),
        (
            fl!("layout-light-theme"),
            light_theme,
            Some(Message::Toolbar(ToolbarMessage::ToggleTheme)),
        ),
    ];
    if let Some(shown) = layout_vis.show_folder_button {
        let message = Message::Toolbar(ToolbarMessage::ToggleFolderButton);
        toggles.insert(3, (fl!("layout-folder-button"), shown, Some(message)));
    }
    if let Some(shown) = layout_vis.show_favorites_button {
        let message = Message::Toolbar(ToolbarMessage::ToggleFavoritesButton);
        toggles.insert(3, (fl!("layout-favorites-button"), shown, Some(message)));
    }
    if let Some(shown) = layout_vis.show_gallery_button {
        let message = Message::Toolbar(ToolbarMessage::ToggleGalleryButton);
        toggles.insert(3, (fl!("layout-gallery-button"), shown, Some(message)));
    }
    toggles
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

    let panel = match open {
        OpenMenu::File => {
            let labels = [
                fl!("file-open"),
                fl!("file-close"),
                fl!("file-settings"),
                fl!("file-quit"),
            ];
            let width = fit_labels(160.0, ITEM_EXTRA, LABEL_SIZE, &labels);
            let [open, close, settings, quit] = labels;
            container(
                column![
                    item(open, Message::Open(OpenMessage::OpenFile)),
                    item(close, Message::Open(OpenMessage::CloseFile)),
                    rule::horizontal(1),
                    item(settings, Message::Settings(SettingsMessage::Open)),
                    rule::horizontal(1),
                    item(quit, Message::Open(OpenMessage::Quit)),
                ]
                .width(width),
            )
            .padding(Padding::from(4))
            .style(theme::panel)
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

            container(
                column(items).spacing(1).width(fit_labels(
                    200.0,
                    CHECKABLE_EXTRA,
                    LABEL_SIZE,
                    ZoomMode::ALL
                        .iter()
                        .map(|mode| mode.label())
                        .chain([fl!("zoom-nearest-neighbor")]),
                )),
            )
            .padding(Padding::from(4))
            .style(theme::panel)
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

            let width = fit_labels(
                if cfg!(windows) { 210.0 } else { 180.0 },
                CHECKABLE_EXTRA,
                LABEL_SIZE,
                SortKey::ALL
                    .iter()
                    .map(|key| key.label())
                    .chain([fl!("sort-descending")])
                    .chain(cfg!(windows).then(|| fl!("sort-explorer"))),
            );
            container(column(items).spacing(1).width(width))
                .padding(Padding::from(4))
                .style(theme::panel)
        }
        OpenMenu::Layout => {
            let toggles = layout_toggles(&layout_vis, light_theme);
            let labels = toggles.iter().map(|(label, ..)| label.clone());
            let width = fit_labels(180.0, TOGGLE_EXTRA, LABEL_SIZE, labels);
            let toggles = toggles.into_iter().map(|(label, active, message)| {
                toggler(active)
                    .label(label)
                    .on_toggle_maybe(message.map(|message| move |_| message.clone()))
                    .size(16)
                    .text_size(13)
                    .font(font())
                    .into()
            });
            container(column(toggles).spacing(6).padding([6, 12]).width(width)).style(theme::panel)
        }
    };

    let panel = mouse_area(panel).on_press(Message::Toolbar(ToolbarMessage::KeepMenuOpen));
    Some(
        container(panel)
            .padding(Padding {
                top: 2.0,
                right: 0.0,
                bottom: 0.0,
                left: open.tab_x() + 2.0,
            })
            .into(),
    )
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
            show_favorites_button: Some(true),
            show_folder_button: Some(true),
            show_gallery_button: Some(true),
            gallery_open: false,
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
        let mut ui = simulator(menu_bar(None, false, None, None, None));
        for tab in ["File", "Zoom", "Sort", "Layout"] {
            assert!(ui.find(tab).is_ok(), "missing tab: {tab}");
        }
    }

    #[test]
    fn the_zoom_menu_stays_shut_over_a_gallery() {
        for (gallery_open, presses) in [(false, 1), (true, 0)] {
            let mut ui = simulator(menu_bar(None, gallery_open, None, None, None));
            let _ = ui.click("Zoom");
            assert_eq!(ui.into_messages().count(), presses);
        }
    }

    #[test]
    fn a_gallery_disables_the_toggles_of_what_it_covers() {
        let pressable = |vis| -> Vec<String> {
            let toggles = layout_toggles(&vis, false).into_iter();
            let pressable = toggles.filter(|(.., message)| message.is_some());
            pressable.map(|(label, ..)| label).collect()
        };
        assert_eq!(pressable(vis()).len(), 9);
        let over = LayoutVisibility {
            gallery_open: true,
            ..vis()
        };
        assert_eq!(
            pressable(over),
            [
                "Footer",
                "Gallery button",
                "Favorites button",
                "Folder button",
                "Checkerboard",
                "Light theme"
            ]
        );
    }

    #[test]
    fn a_build_without_a_gallery_has_no_toggle_for_its_button() {
        let vis = LayoutVisibility {
            show_gallery_button: None,
            ..vis()
        };
        let toggles = layout_toggles(&vis, false);
        assert!(toggles.iter().all(|(label, ..)| label != "Gallery button"));
    }

    #[test]
    fn each_dropdown_starts_at_its_tab() {
        let mut ui = simulator(menu_bar(None, false, None, None, None));
        for menu in OpenMenu::ALL {
            let label = ui.find(menu.label().as_str()).unwrap();
            assert_eq!(label.bounds().x, menu.tab_x() + TAB_PADDING);
        }
    }

    #[test]
    fn menu_labels_stay_on_one_line_in_every_language() {
        for language in crate::i18n::LANGUAGES {
            crate::i18n::set(crate::config::LanguageChoice::Fixed(language));
            let one_line = 1.5 * LABEL_SIZE;
            let mut bar = simulator(menu_bar(None, false, None, None, None));
            for menu in OpenMenu::ALL {
                let tab = bar.find(menu.label().as_str()).unwrap();
                assert!(tab.bounds().height < one_line, "{}", menu.label());
            }
            let mut zoom = simulator(open(OpenMenu::Zoom));
            let zoom_labels = ZoomMode::ALL.iter().map(|mode| mode.label());
            for label in zoom_labels.chain([fl!("zoom-nearest-neighbor")]) {
                let found = zoom.find(label.as_str()).unwrap();
                assert!(found.bounds().height < one_line, "{label}");
            }
            let mut sort = simulator(open(OpenMenu::Sort));
            let sort_labels = SortKey::ALL.iter().map(|key| key.label());
            for label in sort_labels.chain([fl!("sort-descending")]) {
                let found = sort.find(label.as_str()).unwrap();
                assert!(found.bounds().height < one_line, "{label}");
            }
        }
        crate::i18n::set(crate::config::LanguageChoice::Fixed(
            &crate::i18n::LANGUAGES[0],
        ));
    }

    #[test]
    fn the_favorites_button_has_a_toggle_only_while_favorites_are_on() {
        for shown in [None, Some(false), Some(true)] {
            let vis = LayoutVisibility {
                show_favorites_button: shown,
                ..vis()
            };
            let toggles = layout_toggles(&vis, false).into_iter();
            let mut found = toggles.filter(|(label, ..)| label == "Favorites button");
            assert_eq!(found.next().map(|(_, active, _)| active), shown);
        }
    }

    #[test]
    fn the_folder_button_has_a_toggle_only_while_the_panel_is_on() {
        for shown in [None, Some(false), Some(true)] {
            let vis = LayoutVisibility {
                show_folder_button: shown,
                ..vis()
            };
            let toggles = layout_toggles(&vis, false).into_iter();
            let mut found = toggles.filter(|(label, ..)| label == "Folder button");
            assert_eq!(found.next().map(|(_, active, _)| active), shown);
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
