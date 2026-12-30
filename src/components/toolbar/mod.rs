use crate::config::{SortKey, ZoomMode};

#[derive(Debug, Clone)]
pub enum Message {
    ToggleFileMenu,
    ToggleZoomMenu,
    ToggleLayoutMenu,
    ToggleSortMenu,
    SetSortKey(SortKey),
    ToggleSortDirection,
    #[cfg(windows)]
    ToggleExplorerSort,
    DismissOverlay,
    SetZoomMode(ZoomMode),
    ToggleFilmstrip,
    ToggleSlider,
    ToggleFooter,
    ToggleGalleryButton,
    ToggleFavoritesButton,
    ToggleFolderButton,
    ToggleToolbar,
    ToggleTheme,
    ToggleNearestNeighbor,
    /// No-op: swallows a click on a dropdown's surface so it doesn't dismiss.
    KeepMenuOpen,
}
use iced::widget::column;
use iced::{Element, Length, Task};

use crate::app::update::{fire_resort, save_config};
use crate::app::{Message as AppMessage, Shared, Window, recalc_viewport};
use crate::components::{empty, favorites, folder_panel, gallery};
use crate::config::ThemeChoice;
use widget::LayoutVisibility;

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let gallery_button = gallery::toolbar_button(win, shared);
    let favorites_button = favorites::toolbar_button(win, shared);
    let folder_button = folder_panel::toolbar_button(win, shared);
    widget::menu_bar(
        win.open_menu,
        win.gallery_open(),
        gallery_button,
        folder_button,
        favorites_button,
    )
}

pub(crate) fn dropdown<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, AppMessage> {
    let layout_vis = LayoutVisibility {
        show_filmstrip: shared.config.standard.chrome.filmstrip,
        show_slider: shared.config.standard.chrome.slider,
        show_footer: shared.config.standard.chrome.footer,
        show_info: shared.config.standard.chrome.info,
        show_checkerboard: shared.config.standard.display.checkerboard,
        show_gallery_button: gallery::is_enabled(shared)
            .then_some(shared.config.standard.chrome.gallery_button),
        gallery_open: win.gallery_open(),
        show_favorites_button: favorites::is_enabled(shared)
            .then_some(shared.config.standard.chrome.favorites_button),
        show_folder_button: folder_panel::is_enabled(shared)
            .then_some(shared.config.standard.chrome.folder_button),
    };

    if let Some(dropdown) = widget::dropdown(
        win.open_menu,
        shared.config.standard.display.zoom_mode,
        layout_vis,
        shared.config.standard.display.theme == ThemeChoice::Light,
        shared.config.standard.display.nearest_neighbor_zoom,
        widget::SortState {
            key: shared.config.standard.display.sort_key,
            descending: shared.config.standard.display.sort_desc,
            #[cfg(windows)]
            explorer_enabled: shared.config.standard.display.explorer_sort,
            explorer_active: win.viewer().is_some_and(|v| v.explorer_sort_active),
        },
    ) {
        column![dropdown]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        empty()
    }
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::ToggleFileMenu => {
            win.open_menu = if win.open_menu == Some(OpenMenu::File) {
                None
            } else {
                Some(OpenMenu::File)
            };
            Task::none()
        }
        Message::ToggleZoomMenu => {
            win.open_menu = if win.open_menu == Some(OpenMenu::Zoom) {
                None
            } else {
                Some(OpenMenu::Zoom)
            };
            Task::none()
        }
        Message::ToggleLayoutMenu => {
            win.open_menu = if win.open_menu == Some(OpenMenu::Layout) {
                None
            } else {
                Some(OpenMenu::Layout)
            };
            Task::none()
        }
        Message::ToggleSortMenu => {
            win.open_menu = if win.open_menu == Some(OpenMenu::Sort) {
                None
            } else {
                Some(OpenMenu::Sort)
            };
            Task::none()
        }
        #[cfg(windows)]
        Message::ToggleExplorerSort => {
            let before = shared.config.standard.display.clone();
            shared.config.standard.display.explorer_sort =
                !shared.config.standard.display.explorer_sort;
            Task::batch([
                save_config(win, shared),
                crate::app::update::fire_resort_if_changed(win, shared, &before),
            ])
        }
        Message::SetSortKey(key) => {
            #[cfg(windows)]
            if shared.config.standard.display.explorer_sort
                && win.viewer().is_some_and(|v| v.explorer_sort_active)
            {
                return Task::none();
            }
            shared.config.standard.display.sort_key = key;
            Task::batch([save_config(win, shared), fire_resort(win, shared)])
        }
        Message::ToggleSortDirection => {
            #[cfg(windows)]
            if shared.config.standard.display.explorer_sort
                && win.viewer().is_some_and(|v| v.explorer_sort_active)
            {
                return Task::none();
            }
            shared.config.standard.display.sort_desc = !shared.config.standard.display.sort_desc;
            Task::batch([save_config(win, shared), fire_resort(win, shared)])
        }
        Message::DismissOverlay => {
            win.open_menu = None;
            Task::none()
        }
        Message::SetZoomMode(mode) => {
            shared.config.standard.display.zoom_mode = mode;
            let zoom_mode = shared.config.standard.display.zoom_mode;
            let viewport = win.viewport_size;
            if let Some(viewer) = win.viewer_mut() {
                viewer.manual_zoom = false;
                if let Some((w, h)) = viewer.displayed.original_size() {
                    viewer.zoom = crate::app::viewer_math::compute_zoom(zoom_mode, w, h, viewport);
                    viewer.pan = (0.0, 0.0);
                }
            }
            save_config(win, shared)
        }
        Message::ToggleFilmstrip => {
            shared.config.standard.chrome.filmstrip = !shared.config.standard.chrome.filmstrip;
            recalc_viewport(win, shared);
            let saved = save_config(win, shared);
            if !shared.config.standard.chrome.filmstrip {
                return saved;
            }
            // The other windows follow in the app-level update.
            let scroll = crate::components::filmstrip::show_at_cursor(win);
            Task::batch([saved, scroll])
        }
        Message::ToggleSlider => {
            shared.config.standard.chrome.slider = !shared.config.standard.chrome.slider;
            recalc_viewport(win, shared);
            save_config(win, shared)
        }
        Message::ToggleFooter => {
            shared.config.standard.chrome.footer = !shared.config.standard.chrome.footer;
            recalc_viewport(win, shared);
            save_config(win, shared)
        }
        Message::ToggleGalleryButton => {
            let shown = &mut shared.config.standard.chrome.gallery_button;
            *shown = !*shown;
            save_config(win, shared)
        }
        Message::ToggleFavoritesButton => {
            let shown = &mut shared.config.standard.chrome.favorites_button;
            *shown = !*shown;
            save_config(win, shared)
        }
        Message::ToggleFolderButton => {
            let shown = &mut shared.config.standard.chrome.folder_button;
            *shown = !*shown;
            save_config(win, shared)
        }
        Message::ToggleToolbar => {
            shared.config.standard.chrome.toolbar = !shared.config.standard.chrome.toolbar;
            recalc_viewport(win, shared);
            save_config(win, shared)
        }
        Message::ToggleTheme => {
            shared.config.standard.display.theme = match shared.config.standard.display.theme {
                ThemeChoice::Dark => ThemeChoice::Light,
                ThemeChoice::Light => ThemeChoice::Dark,
            };
            save_config(win, shared)
        }
        Message::ToggleNearestNeighbor => {
            shared.config.standard.display.nearest_neighbor_zoom =
                !shared.config.standard.display.nearest_neighbor_zoom;
            save_config(win, shared)
        }
        Message::KeepMenuOpen => Task::none(),
    }
}
mod widget;

pub(crate) use widget::OpenMenu;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::app::test_support::{empty_app, into_app, open_menu_on, viewing_app};

    #[test]
    fn file_menu_toggles_open_and_closed() {
        let mut app = empty_app();
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFileMenu);
        assert!(app.window.open_menu == Some(OpenMenu::File));
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFileMenu);
        assert!(app.window.open_menu.is_none());
    }

    #[test]
    fn opening_a_second_menu_replaces_the_first() {
        let mut app = empty_app();
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFileMenu);
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleZoomMenu);
        assert!(app.window.open_menu == Some(OpenMenu::Zoom));
    }

    #[test]
    fn dismiss_overlay_closes_any_menu() {
        let mut app = empty_app();
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleLayoutMenu);
        let _ = update(&mut app.window, &mut app.shared, Message::DismissOverlay);
        assert!(app.window.open_menu.is_none());
    }

    #[test]
    fn showing_the_filmstrip_positions_it_on_the_cursor() {
        let names: Vec<String> = (0..1000).map(|i| format!("{i:04}.png")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = viewing_app(&refs, 600);
        app.shared.config.standard.chrome.filmstrip = false;
        app.viewer_mut().unwrap().filmstrip_scroll_x = 0.0;
        let window_w = app.window.window_size.width;
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFilmstrip);
        // Lands where opening at 600 with the strip on would, not at the start.
        let expected = crate::components::filmstrip::open_offset(600, window_w, 1000);
        assert_eq!(app.viewer().unwrap().filmstrip_scroll_x, expected);
        assert!(expected > 0.0);
    }

    #[test]
    fn layout_toggles_flip_their_config_flags() {
        let mut app = empty_app();
        let (filmstrip, slider, footer) = (
            app.shared.config.standard.chrome.filmstrip,
            app.shared.config.standard.chrome.slider,
            app.shared.config.standard.chrome.footer,
        );
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFilmstrip);
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleSlider);
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleFooter);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleGalleryButton,
        );
        assert!(!app.shared.config.standard.chrome.gallery_button);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleFavoritesButton,
        );
        assert!(app.shared.config.standard.chrome.favorites_button);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleFolderButton,
        );
        assert!(!app.shared.config.standard.chrome.folder_button);
        assert_eq!(app.shared.config.standard.chrome.filmstrip, !filmstrip);
        assert_eq!(app.shared.config.standard.chrome.slider, !slider);
        assert_eq!(app.shared.config.standard.chrome.footer, !footer);
    }

    #[test]
    fn toggling_the_toolbar_keeps_the_context_menu_in_place() {
        let mut app = viewing_app(&["/pics/a.png"], 0);
        app.window.last_cursor_pos = iced::Point::new(200.0, 100.0);
        open_menu_on(&mut app, "/pics/a.png");
        let before = app.shared.config.standard.chrome.toolbar;
        let size = app.window.window_size;
        let (mut app, id) = into_app(app);

        let copy_path = |app: &App| {
            let view = crate::app::view(app, id);
            let mut ui = iced_test::Simulator::with_size(Default::default(), size, view);
            ui.find("Copy file path").unwrap().bounds()
        };
        let place = copy_path(&app);
        for shown in [!before, before] {
            let win = app.windows.get_mut(&id).unwrap();
            let _ = update(win, &mut app.shared, Message::ToggleToolbar);
            assert_eq!(app.shared.config.standard.chrome.toolbar, shown);
            assert_eq!(copy_path(&app), place);
        }
    }

    #[test]
    fn toggle_theme_swaps_dark_and_light() {
        let mut app = empty_app();
        app.shared.config.standard.display.theme = ThemeChoice::Dark;
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleTheme);
        assert_eq!(app.shared.config.standard.display.theme, ThemeChoice::Light);
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleTheme);
        assert_eq!(app.shared.config.standard.display.theme, ThemeChoice::Dark);
    }

    #[test]
    fn toggle_nearest_neighbor_flips_config() {
        let mut app = empty_app();
        let before = app.shared.config.standard.display.nearest_neighbor_zoom;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleNearestNeighbor,
        );
        assert_eq!(
            app.shared.config.standard.display.nearest_neighbor_zoom,
            !before
        );
    }

    #[test]
    fn set_zoom_mode_keeps_the_menu_open_and_clears_manual_zoom() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.open_menu = Some(OpenMenu::Zoom);
        app.viewer_mut().unwrap().manual_zoom = true;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetZoomMode(ZoomMode::default()),
        );
        assert_eq!(app.window.open_menu, Some(OpenMenu::Zoom));
        assert_eq!(
            app.shared.config.standard.display.zoom_mode,
            ZoomMode::default()
        );
        assert!(!app.viewer().unwrap().manual_zoom);
    }

    #[test]
    fn set_sort_key_keeps_the_menu_open_and_records_the_key() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.open_menu = Some(OpenMenu::Sort);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetSortKey(SortKey::default()),
        );
        assert_eq!(app.window.open_menu, Some(OpenMenu::Sort));
        assert_eq!(
            app.shared.config.standard.display.sort_key,
            SortKey::default()
        );
    }

    #[test]
    fn keeping_the_menu_open_is_a_noop() {
        let mut app = viewing_app(&["a.png"], 0);
        app.window.open_menu = Some(OpenMenu::Layout);
        let _ = update(&mut app.window, &mut app.shared, Message::KeepMenuOpen);
        assert_eq!(app.window.open_menu, Some(OpenMenu::Layout));
    }

    #[test]
    fn toggle_sort_direction_flips_config() {
        let mut app = viewing_app(&["a.png"], 0);
        let before = app.shared.config.standard.display.sort_desc;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleSortDirection,
        );
        assert_eq!(app.shared.config.standard.display.sort_desc, !before);
    }

    #[cfg(windows)]
    #[test]
    fn opening_the_sort_menu_does_not_repeat_explorer_detection() {
        let mut app = viewing_app(&["a.png"], 0);
        app.shared.config.standard.display.explorer_sort = true;
        let _ = update(&mut app.window, &mut app.shared, Message::ToggleSortMenu);
        assert_eq!(app.viewer().unwrap().sort_request.get(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn explorer_detection_locks_manual_sort_only_while_enabled() {
        let mut app = viewing_app(&["a.png"], 0);
        app.shared.config.standard.display.explorer_sort = true;
        app.viewer_mut().unwrap().explorer_sort_active = true;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetSortKey(SortKey::Size),
        );
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleSortDirection,
        );
        assert_eq!(app.shared.config.standard.display.sort_key, SortKey::Name);
        assert!(!app.shared.config.standard.display.sort_desc);
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleExplorerSort,
        );
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::SetSortKey(SortKey::Size),
        );
        assert_eq!(app.shared.config.standard.display.sort_key, SortKey::Size);
        app.shared.config.standard.display.explorer_sort = true;
        app.viewer_mut().unwrap().explorer_sort_active = false;
        let _ = update(
            &mut app.window,
            &mut app.shared,
            Message::ToggleSortDirection,
        );
        assert!(app.shared.config.standard.display.sort_desc);
    }
}
