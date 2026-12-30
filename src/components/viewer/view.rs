use iced::widget::{Space, Stack, center, column, container, mouse_area};
use iced::{Element, Length, mouse};

use crate::app::state::{Direction, DisplayedImage, Session, Viewer};
use crate::app::{Message, Shared, Window};
use crate::components::{
    context_menu, empty, filmstrip, footer, info_panel, nav_slider, video_controls,
};
use crate::i18n::fl;
use crate::ui;

use super as viewer;

pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, Message> {
    if let Some(gallery) = crate::components::gallery::view(win, shared) {
        return gallery;
    }
    match &win.session {
        // Keep the drop prompt out of the way while an open is scanning.
        Session::Empty if win.opening_since.is_some() => ui::image_display::empty_viewport(),
        Session::Empty => ui::image_display::drop_prompt(),
        Session::Viewing(viewer) => {
            // Invariant: the image area shows only the title-bar file, or nothing.
            debug_assert!(
                matches!(viewer.displayed, DisplayedImage::None)
                    || viewer.displayed_path.as_deref() == Some(viewer.nav.current()),
                "image area diverged from the navigation cursor"
            );

            let image_view = image_view(win, shared);

            let hide_cursor = crate::components::video_controls::hide_idle_cursor(
                viewer.video.session.as_ref().is_some_and(|s| s.playing),
                viewer.video.seek_drag.is_some(),
                viewer.video.controls_opacity > 0.0,
            );

            let interactive = mouse_area(image_view)
                .on_press(Message::Viewer(viewer::Message::DragStart))
                .on_right_press(Message::ContextMenu(context_menu::Message::Show))
                .on_scroll(|delta| {
                    let y = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => y,
                        mouse::ScrollDelta::Pixels { y, .. } => {
                            if y > 0.0 {
                                1.0
                            } else if y < 0.0 {
                                -1.0
                            } else {
                                0.0
                            }
                        }
                    };
                    Message::Viewer(viewer::Message::ScrollZoom(y))
                })
                .on_double_click(Message::Viewer(viewer::Message::ResetZoom));
            let interactive = if hide_cursor {
                interactive.interaction(mouse::Interaction::Hidden)
            } else {
                interactive
            };

            let media: Element<'_, Message> = if edge_nav_active(win, shared, viewer, hide_cursor) {
                // Keep the strips clear of the video transport bar at the bottom.
                let reserve = if viewer.video.controls_opacity > 0.0 {
                    VIDEO_CONTROLS_RESERVE
                } else {
                    0.0
                };
                Stack::with_children(vec![
                    interactive.into(),
                    edge_overlay(viewer.edge_hover, reserve),
                ])
                .into()
            } else {
                interactive.into()
            };

            // Tag the image area with a stable id so its true laid-out size can be
            // measured, keeping the viewport in step with what iced actually renders
            // rather than the chrome estimate. A Fill container is layout-neutral.
            let media: Element<'_, Message> = container(media)
                .width(Length::Fill)
                .height(Length::Fill)
                .id(crate::app::measure::image_area_id(win.id))
                .into();

            // Info panel sits beside the image (not over it).
            let image_cell: Element<'_, Message> =
                if !win.fullscreen && shared.config.standard.chrome.info {
                    let file_name = viewer
                        .nav
                        .current()
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let details: Vec<(String, String)> = vec![
                        (
                            fl!("info-dimensions"),
                            viewer
                                .displayed
                                .original_size()
                                .map(|(w, h)| ui::format_dimensions(w, h))
                                .unwrap_or_else(|| "…".to_string()),
                        ),
                        (
                            fl!("info-file-size"),
                            ui::file_size_label(viewer.current_file_size),
                        ),
                        (fl!("info-position"), viewer.nav.position_label()),
                    ];
                    let exif = viewer
                        .exif
                        .as_ref()
                        .filter(|(p, _)| p.as_path() == viewer.nav.current())
                        .map(|(_, fields)| fields.as_slice());
                    iced::widget::row![media, info_panel::view(&file_name, &details, exif)].into()
                } else {
                    media
                };

            // The chrome below renders in every display state. It must
            // never flash away while an image loads.
            let mut col = column![image_cell];

            if !win.fullscreen {
                if shared.config.standard.chrome.filmstrip {
                    col = col.push(filmstrip::view(win, shared));
                }
                if shared.config.standard.chrome.slider {
                    col = col.push(nav_slider::view(win, shared));
                }
                if shared.config.standard.chrome.footer {
                    let dims = viewer
                        .displayed
                        .original_size()
                        .map(|(w, h)| ui::format_dimensions(w, h))
                        .unwrap_or_else(|| "…".to_string());

                    let zoom = if viewer.displayed.original_size().is_some() {
                        format!("{}%", (viewer.zoom * 100.0).round() as u32)
                    } else {
                        "…".to_string()
                    };

                    let footer = footer::view(
                        &dims,
                        &ui::file_size_label(viewer.current_file_size),
                        &zoom,
                        &viewer.nav.position_label(),
                        viewer.pending_since,
                        crate::components::favorites::footer_star(win, shared),
                    );
                    col = col.push(footer);
                }
            }

            col.into()
        }
    }
}

fn image_view<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, Message> {
    let Some(viewer) = win.viewer() else {
        return ui::image_display::empty_viewport();
    };

    // Full images and blurred placeholders render through the same path:
    // zoom/pan run on the true dimensions either way.
    let image_view: Element<'_, Message> = match &viewer.displayed {
        DisplayedImage::None => ui::image_display::empty_viewport(),
        DisplayedImage::Full { original_size } => {
            // The on-screen pixels are derived from the shared store at render
            // time: the cache lease's cell texture, else the thumbnail blur. The
            // display owns nothing, so it always reflects what the store holds and
            // can never show a black frame.
            let path = viewer.displayed_path.as_deref();
            let texture = path
                .and_then(|p| viewer.cache.get(p))
                .and_then(|lease| lease.texture());
            match texture {
                Some(texture) => ui::image_surface::view(
                    win.id,
                    Some(texture),
                    *original_size,
                    viewer.rotation,
                    viewer.zoom,
                    viewer.pan,
                    shared.config.standard.display.nearest_neighbor_zoom,
                    shared.config.advanced.scaling.downscale_kernel,
                    shared.config.standard.display.zoom_mode,
                    viewer.manual_zoom,
                ),
                // Evicted with no thumbnail (rare and brief): a refocus
                // re-decodes behind this empty frame.
                None => blur_fallback(viewer, shared, win, path),
            }
        }
        DisplayedImage::Animated { original_size } => {
            // Like a still, the frame is derived at render time from its resource
            // owner (the player's current frame texture), else the thumbnail blur.
            match viewer.anim_player.current_texture() {
                Some(texture) => ui::image_surface::view(
                    win.id,
                    Some(texture),
                    *original_size,
                    viewer.rotation,
                    viewer.zoom,
                    viewer.pan,
                    shared.config.standard.display.nearest_neighbor_zoom,
                    shared.config.advanced.scaling.downscale_kernel,
                    shared.config.standard.display.zoom_mode,
                    viewer.manual_zoom,
                ),
                None => blur_fallback(viewer, shared, win, viewer.displayed_path.as_deref()),
            }
        }
        DisplayedImage::Placeholder(thumb) => {
            // Placeholders always smooth: the bilinear upscale IS the blur.
            ui::image_display::image_display(
                &thumb.handle,
                thumb.size,
                thumb.original_size,
                viewer.zoom,
                viewer.pan,
                (win.viewport_size.width, win.viewport_size.height),
                (win.image_area_origin.x, win.image_area_origin.y),
                ui::image_surface::scale_factor_for(win.id),
                false,
            )
        }
        DisplayedImage::Video { .. } => match viewer.video.frame.clone() {
            #[cfg(feature = "video")]
            Some(frame) => ui::video_surface::view(
                frame,
                viewer.video.session.as_ref().map_or(0, |s| s.id()),
                viewer.rotation,
                viewer.zoom,
                viewer.pan,
                shared.config.standard.display.nearest_neighbor_zoom,
                shared.config.advanced.scaling.video_high_quality_scaling,
                shared.config.standard.display.zoom_mode,
                viewer.manual_zoom,
            ),
            // No frame yet, or one dropped on release: the thumbnail blur
            // stands in, exactly like a still or animation without a texture.
            _ => blur_fallback(viewer, shared, win, viewer.displayed_path.as_deref()),
        },
        DisplayedImage::Error(failure) => ui::image_display::error_viewport(&failure.to_string()),
    };

    // Behind non-surface content, a warmup surface builds the image pipeline
    // up front. Only a resident texture actually drives the surface: a Full
    // display still waiting on its upload draws the thumbnail blur through the
    // plain image widget, and without the warmup the pipeline (and its upload
    // thread) would never build, so the texture could never arrive.
    let drives_surface = match &viewer.displayed {
        DisplayedImage::Full { .. } => viewer
            .displayed_path
            .as_deref()
            .and_then(|p| viewer.cache.get(p))
            .and_then(|lease| lease.texture())
            .is_some(),
        DisplayedImage::Animated { .. } => viewer.anim_player.current_texture().is_some(),
        _ => false,
    };
    let image_view: Element<'_, Message> = if drives_surface {
        image_view
    } else {
        Stack::with_children(vec![ui::image_surface::warmup(), image_view]).into()
    };

    // Optional checkerboard behind the image reveals transparency.
    let image_view: Element<'_, Message> = if shared.config.standard.display.checkerboard
        && !matches!(
            viewer.displayed,
            DisplayedImage::None | DisplayedImage::Error(_)
        ) {
        Stack::with_children(vec![ui::checkerboard::checkerboard(), image_view]).into()
    } else {
        image_view
    };

    // Video transport controls, faded in/out by the per-tick opacity ease.
    match &viewer.video.session {
        Some(session) if viewer.video.controls_opacity > 0.0 => Stack::with_children(vec![
            image_view,
            video_controls::view(session, viewer, viewer.video.controls_opacity),
        ])
        .into(),
        _ => image_view,
    }
}

/// The thumbnail blur that stands in for a still, animation, or video with no
/// texture yet: peek the cached thumb for `path` and draw it, else an empty
/// frame. Shared by the three display arms that can lack a texture.
fn blur_fallback<'a>(
    viewer: &'a Viewer,
    shared: &'a Shared,
    win: &'a Window,
    path: Option<&'a std::path::Path>,
) -> Element<'a, Message> {
    match path.and_then(|p| {
        shared
            .thumbs
            .peek(&crate::media::pipeline::thumb_key(&viewer.source, p))
            .map(|thumb| viewer.blur_thumb(thumb))
    }) {
        Some(thumb) => ui::image_display::image_display(
            &thumb.handle,
            thumb.size,
            thumb.original_size,
            viewer.zoom,
            viewer.pan,
            (win.viewport_size.width, win.viewport_size.height),
            (win.image_area_origin.x, win.image_area_origin.y),
            ui::image_surface::scale_factor_for(win.id),
            false,
        ),
        None => ui::image_display::empty_viewport(),
    }
}

/// Bottom strip inset clearing the video transport bar (about its height).
const VIDEO_CONTROLS_RESERVE: f32 = 44.0;

// Yield to any open overlay: a strip would steal its hover and dismiss it.
fn edge_nav_active(win: &Window, shared: &Shared, viewer: &Viewer, hide_cursor: bool) -> bool {
    shared.config.standard.files.mouse_nav
        && viewer.nav.len() > 1
        && !hide_cursor
        && win.open_menu.is_none()
        && win.context_menu_pos.is_none()
        && win.modal.is_none()
        && !win.help_open
        && !win.zoom_slider_open
        && !win.folder_panel.is_open()
}

/// Left and right edge-navigation strips over the image. `bottom_reserve`
/// keeps them clear of the video transport bar.
fn edge_overlay<'a>(hovered: Option<Direction>, bottom_reserve: f32) -> Element<'a, Message> {
    const STRIP_WIDTH: f32 = 64.0;

    let zone = |dir: Direction, side: iced::Alignment| {
        let arrow: Element<'a, Message> = if hovered == Some(dir) {
            let glyph = match dir {
                Direction::Backward => ui::icons::chevron_left(),
                Direction::Forward => ui::icons::chevron_right(),
            };
            container(glyph.size(22))
                .width(Length::Fixed(36.0))
                .height(Length::Fixed(36.0))
                .align_x(iced::Alignment::Center)
                .align_y(iced::Alignment::Center)
                .style(crate::ui::theme::edge_nav_arrow)
                .into()
        } else {
            Space::new().into()
        };
        mouse_area(
            container(arrow)
                .width(Length::Fixed(STRIP_WIDTH))
                .height(Length::Fill)
                .align_x(side)
                .align_y(iced::Alignment::Center)
                .padding(12),
        )
        .interaction(mouse::Interaction::Pointer)
        .on_enter(Message::Viewer(viewer::Message::EdgeEnter(dir)))
        .on_exit(Message::Viewer(viewer::Message::EdgeExit))
        .on_press(Message::Viewer(viewer::Message::EdgePress(dir)))
        // The strip sits above the image, so it raises the context menu itself.
        .on_right_press(Message::ContextMenu(context_menu::Message::Show))
    };

    let strips = iced::widget::row![
        zone(Direction::Backward, iced::Alignment::Start),
        Space::new().width(Length::Fill),
        zone(Direction::Forward, iced::Alignment::End),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    container(strips)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding::ZERO.bottom(bottom_reserve))
        .into()
}

pub(crate) fn spinner<'a>(win: &'a Window, shared: &'a Shared) -> Element<'a, Message> {
    let footer_visible = shared.config.standard.chrome.footer && !win.fullscreen;
    if let Some(since) = win.opening_since {
        return center(ui::spinner::spinner(since)).into();
    }
    let loading = win
        .viewer()
        // It has its own.
        .filter(|viewer| !viewer.gallery_open())
        .and_then(|viewer| Some((&viewer.displayed, viewer.pending_since?)));
    match loading {
        Some((DisplayedImage::None, since)) => center(ui::spinner::spinner(since)).into(),
        Some((_, since)) if !footer_visible => container(ui::spinner::spinner_sized(since, 14.0))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::Alignment::End)
            .align_y(iced::Alignment::End)
            .padding(12)
            .into(),
        _ => empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::app::test_support::viewing_app;
    use crate::components::toolbar::OpenMenu;

    #[test]
    fn it_spins_only_while_something_loads_out_of_the_footers_sight() {
        use crate::app::test_support::draw_at;
        use iced::time::Instant;
        use iced::window::RedrawRequest;
        let since = Instant::now();
        let spins = |app: &crate::app::test_support::TestApp| {
            let (next, _) = draw_at(spinner(&app.window, &app.shared), since);
            next != RedrawRequest::Wait
        };
        let mut app = viewing_app(&["a.png"], 0);
        app.shared.config.standard.chrome.footer = true;
        app.viewer_mut().unwrap().pending_since = None;
        assert!(!spins(&app));
        app.viewer_mut().unwrap().pending_since = Some(since);
        assert!(spins(&app));

        // Over an image, the footer has the spinner if it is there.
        app.viewer_mut().unwrap().displayed = DisplayedImage::Full {
            original_size: (10, 10),
        };
        assert!(!spins(&app));
        app.shared.config.standard.chrome.footer = false;
        assert!(spins(&app));

        app.viewer_mut().unwrap().pending_since = None;
        assert!(!spins(&app));
        app.window.opening_since = Some(since);
        assert!(spins(&app));
    }

    #[test]
    fn edge_nav_is_on_by_default_with_several_files() {
        let app = viewing_app(&["a.png", "b.png"], 0);
        assert!(edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn edge_nav_is_off_for_a_single_file() {
        let app = viewing_app(&["only.png"], 0);
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn edge_nav_is_off_when_the_setting_is_disabled() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.shared.config.standard.files.mouse_nav = false;
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn an_open_dropdown_stands_the_strips_down() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.open_menu = Some(OpenMenu::File);
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn an_open_context_menu_stands_the_strips_down() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.context_menu_pos = Some(iced::Point::ORIGIN);
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn an_open_modal_stands_the_strips_down() {
        let mut app = viewing_app(&["a.png", "b.png"], 0);
        app.window.modal = Some(Modal::Settings);
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            false
        ));
    }

    #[test]
    fn an_idle_hidden_cursor_stands_the_strips_down() {
        let app = viewing_app(&["a.png", "b.png"], 0);
        assert!(!edge_nav_active(
            &app.window,
            &app.shared,
            app.viewer().unwrap(),
            true
        ));
    }
}
