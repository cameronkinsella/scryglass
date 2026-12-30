use std::sync::Arc;

use iced::widget::tooltip::Position;
use iced::widget::{Stack, button, center, column, container, row, rule};
use iced::{Border, Color, Element, Length, Theme};

use super::Message;
use super::state::{Frame, Gallery, shape};
use super::widget::{self, Contents, Shown, Style};
use crate::app::state::Viewer;
use crate::app::{Message as AppMessage, Shared, Window};
use crate::components::{context_menu, empty, footer};
use crate::i18n::fl;
use crate::media::copies::Quality;
use crate::media::pipeline::thumb_key;
use crate::ui::{self, gallery_surface::Texture, theme};

/// The button that opens and closes the gallery, set apart from the menus by a
/// line. `None` when it is turned off.
pub(crate) fn toolbar_button<'a>(win: &Window, shared: &Shared) -> Option<Element<'a, AppMessage>> {
    if !super::is_enabled(shared) || !shared.config.standard.chrome.gallery_button {
        return None;
    }
    let toggle = AppMessage::Gallery(Message::Toggle);
    let icon = ui::icons::grid_threexthree_gap_fill().size(14);
    let button = button(center(icon))
        .on_press_maybe(win.viewer().map(|_| toggle))
        .padding(0)
        .width(30)
        .height(Length::Fill)
        .style(if win.gallery_open() {
            theme::menu_tab_active
        } else {
            theme::menu_tab
        });
    let tip = ui::with_tip(button, fl!("gallery-tip"), Position::Bottom);
    let line = container(rule::vertical(1)).padding([5, 5]);
    Some(row![line, tip].into())
}

/// The gallery and its footer, `None` while the window shows an image.
pub(crate) fn view<'a>(win: &'a Window, shared: &'a Shared) -> Option<Element<'a, AppMessage>> {
    let viewer = win.viewer()?;
    let gallery = viewer.gallery.as_deref().filter(|gallery| gallery.open)?;
    let content = if gallery.shown {
        photos(win, viewer, gallery, shared)
    } else {
        center(ui::spinner::spinner(gallery.opened_at)).into()
    };
    // Textures can't be made until a window has drawn an image surface.
    let content = Stack::with_children(vec![ui::image_surface::warmup(), content]);
    let mut page = column![content];
    if !win.fullscreen && shared.config.standard.chrome.footer {
        page = page.push(footer::count(viewer.nav.len()));
    }
    Some(page.into())
}

fn photos<'a>(
    win: &'a Window,
    viewer: &'a Viewer,
    gallery: &'a Gallery,
    shared: &'a Shared,
) -> Element<'a, AppMessage> {
    let high_quality = shared.config.advanced.scaling.video_high_quality_scaling;
    let playing = gallery.playing.as_ref().and_then(|playing| {
        let player = player(playing.frame.as_ref()?, high_quality)?;
        Some((playing.index, player))
    });
    let list = gallery.list();
    let photos = widget::gallery(Contents {
        files: gallery.files.clone(),
        sizes: gallery.sizes.clone(),
        shape: shape(&shared.config.advanced.gallery),
        open_at: gallery.open_at,
        current: viewer.nav.cursor(),
        scale: gallery.scale,
        picture: Box::new(move |index| picture(viewer, gallery, shared, index)),
        loading: Box::new(move |index| gallery.is_loading(index, &viewer.source, &shared.gallery)),
        badge: Box::new(move |index| gallery.badge(index)),
        playing,
        interactive: super::is_interactive(win),
        marked: win.marked_thumbnail(),
        style,
        on_view: Box::new(move |tiles, scale| {
            AppMessage::Gallery(Message::Viewed { list, tiles, scale })
        }),
        on_rest: Box::new(move |index| AppMessage::Gallery(Message::Rested { list, index })),
        on_open: Box::new(move |index| AppMessage::Gallery(Message::Open { list, index })),
        on_open_beside: Box::new(move |index| {
            AppMessage::Gallery(Message::OpenInNewWindow { list, index })
        }),
        // A dialog lets clicks through to the photos.
        on_menu: win.modal.is_none().then(|| {
            Box::new(move |index| AppMessage::Gallery(Message::Menu { list, index })) as _
        }),
        on_wheel: win
            .context_menu_pos
            .map(|_| AppMessage::ContextMenu(context_menu::Message::Dismiss)),
    });
    // Always a backdrop, so the photos keep their place in the tree and with it
    // their scroll position.
    let backdrop = if shared.config.standard.display.checkerboard {
        ui::checkerboard::checkerboard()
    } else {
        empty()
    };
    Stack::with_children(vec![backdrop, photos]).into()
}

/// The best picture there is of a photo.
fn picture(viewer: &Viewer, gallery: &Gallery, shared: &Shared, index: usize) -> Option<Shown> {
    let shown = |texture: &ui::image_surface::Keepalive, shrink| {
        let texture = Arc::downgrade(texture);
        Shown { texture, shrink }
    };
    if let Some(playing) = &gallery.playing
        && playing.index == index
        && let Some(Frame::Image(texture)) = &playing.frame
    {
        return Some(shown(texture, true));
    }
    let path = &gallery.files[index];
    let key = thumb_key(&viewer.source, path);
    let copies = &shared.gallery.copies;
    let copy = copies.texture(&key, &gallery.claimant);
    let sharp = copies
        .picture(&key)
        .is_some_and(|picture| picture.quality == Quality::Sharp);
    if let Some(copy) = copy
        && sharp
    {
        return Some(shown(copy, false));
    }
    let loaded = viewer
        .cache
        .get(path)
        .and_then(|lease| lease.texture())
        .filter(|texture| texture.view().is_some());
    match loaded {
        Some(texture) => Some(shown(&texture, true)),
        None => copy.map(|copy| shown(copy, false)),
    }
}

/// The surface a playing video is drawn on. A playing animation is a texture
/// like any photo's.
#[cfg(feature = "video")]
fn player(frame: &Frame, high_quality: bool) -> Option<Element<'static, AppMessage>> {
    let Frame::Video(id, frame) = frame else {
        return None;
    };
    Some(ui::video_surface::view(
        frame.clone(),
        *id,
        0,
        1.0,
        (0.0, 0.0),
        false,
        high_quality,
        crate::config::ZoomMode::Auto,
        false,
    ))
}

#[cfg(not(feature = "video"))]
fn player(_frame: &Frame, _high_quality: bool) -> Option<Element<'static, AppMessage>> {
    None
}

fn style(theme: &Theme) -> Style {
    let hovered = theme::thumb(theme, iced::widget::button::Status::Hovered).border;
    let color = |style: container::Style| match style.background {
        Some(iced::Background::Color(color)) => color,
        _ => Color::TRANSPARENT,
    };
    Style {
        placeholder: color(theme::thumb_placeholder(theme)),
        hovered: Border {
            radius: 0.0.into(),
            ..hovered
        },
        marked: color(theme::thumb_light(theme)),
        // As if the photo were that much fainter.
        dimmed: theme.palette().background.scale_alpha(1.0 - theme::DIMMED),
    }
}
