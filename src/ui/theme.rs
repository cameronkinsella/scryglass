//! Semantic color tokens and the application themes.
//!
//! All chrome colors live here. Widget modules must not hardcode colors.
//! The dark palette is near-black and neutral (no blue cast) so photos pop;
//! the light palette mirrors it for bright environments.

use std::sync::LazyLock;

#[cfg(feature = "folder-panel")]
use iced::border::Radius;
use iced::theme::Palette;
use iced::widget::button;
use iced::widget::container;
use iced::widget::slider;
use iced::widget::text;
use iced::{Background, Border, Color, Shadow, Theme, Vector};

/// Semantic colors used across the UI.
pub struct Tokens {
    /// Window and image-viewport background.
    pub bg_base: Color,
    /// Toolbar, footer, and other chrome bars.
    pub bg_surface: Color,
    /// Menus, dialogs, and floating panels.
    pub bg_elevated: Color,
    /// Primary text.
    pub text_primary: Color,
    /// De-emphasized text (hints, prompts, labels).
    pub text_secondary: Color,
    /// Selection, highlights, slider fill.
    pub accent: Color,
    /// Destructive actions and errors.
    pub danger: Color,
    /// Panel outlines and separators.
    pub border: Color,
}

const fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

const fn with_alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub const DARK: Tokens = Tokens {
    bg_base: rgb8(0x0E, 0x0E, 0x10),
    bg_surface: rgb8(0x18, 0x18, 0x1B),
    bg_elevated: rgb8(0x22, 0x22, 0x26),
    text_primary: rgb8(0xE6, 0xE6, 0xE9),
    text_secondary: rgb8(0x98, 0x98, 0x9F),
    accent: rgb8(0x6C, 0xA0, 0xDC),
    danger: rgb8(0xD9, 0x53, 0x4F),
    border: rgb8(0x2E, 0x2E, 0x33),
};

pub const LIGHT: Tokens = Tokens {
    bg_base: rgb8(0xFA, 0xFA, 0xFB),
    bg_surface: rgb8(0xF0, 0xF0, 0xF2),
    bg_elevated: rgb8(0xFF, 0xFF, 0xFF),
    text_primary: rgb8(0x1A, 0x1A, 0x1E),
    text_secondary: rgb8(0x5A, 0x5A, 0x64),
    accent: rgb8(0x3B, 0x82, 0xC4),
    danger: rgb8(0xC7, 0x3E, 0x3A),
    border: rgb8(0xD4, 0xD4, 0xDC),
};

static DARK_THEME: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "Scryglass Dark",
        Palette {
            background: DARK.bg_base,
            text: DARK.text_primary,
            primary: DARK.accent,
            success: rgb8(0x3F, 0xB6, 0x8B),
            warning: rgb8(0xD9, 0xA0, 0x3F),
            danger: DARK.danger,
        },
    )
});

static LIGHT_THEME: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "Scryglass Light",
        Palette {
            background: LIGHT.bg_base,
            text: LIGHT.text_primary,
            primary: LIGHT.accent,
            success: rgb8(0x2E, 0x8B, 0x6A),
            warning: rgb8(0xB0, 0x7D, 0x2B),
            danger: LIGHT.danger,
        },
    )
});

/// The dark application theme (default).
pub fn dark() -> Theme {
    DARK_THEME.clone()
}

/// The light application theme.
pub fn light() -> Theme {
    LIGHT_THEME.clone()
}

/// Tokens for the active theme.
pub fn tokens(theme: &Theme) -> &'static Tokens {
    if theme.extended_palette().is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

// ---------------------------------------------------------------------------
// Shared style functions
// ---------------------------------------------------------------------------

/// Chrome bar background (toolbar, footer).
pub fn surface(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(tokens(theme).bg_surface)),
        ..container::Style::default()
    }
}

/// Floating panel (dropdown menus, context menu, dialogs).
pub fn panel(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.bg_elevated)),
        border: Border {
            color: t.border,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow {
            color: with_alpha(Color::BLACK, 0.4),
            offset: Vector::new(0.0, 3.0),
            blur_radius: 12.0,
        },
        ..container::Style::default()
    }
}

/// Translucent backing disc so the edge arrows read over any image.
pub fn edge_nav_arrow(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(t.bg_elevated, 0.55))),
        text_color: Some(t.text_primary),
        border: Border {
            color: with_alpha(t.border, 0.6),
            width: 1.0,
            radius: 18.0.into(),
        },
        ..container::Style::default()
    }
}

/// De-emphasized text (prompts, hints).
pub fn secondary_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).text_secondary),
    }
}

/// Primary text at this opacity.
pub fn faded_text(theme: &Theme, opacity: f32) -> Color {
    with_alpha(tokens(theme).text_primary, opacity)
}

/// Accent-colored text for section labels.
pub fn accent_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).accent),
    }
}

/// The gold of a star and of an archive's icon.
#[cfg(any(feature = "favorites", feature = "folder-panel"))]
pub fn gold(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().warning),
    }
}

/// A list row, tinted while the keyboard is on it.
#[cfg(feature = "folder-panel")]
pub fn list_row(selected: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| container::Style {
        background: selected.then(|| Background::Color(with_alpha(tokens(theme).accent, 0.24))),
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// `style` with other corners, for buttons that join into one shape.
#[cfg(feature = "folder-panel")]
pub fn with_corners(
    style: fn(&Theme, button::Status) -> button::Style,
    radius: Radius,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let style = style(theme, status);
        let border = Border {
            radius,
            ..style.border
        };
        button::Style { border, ..style }
    }
}

/// The frame of a text field on a floating panel.
#[cfg(feature = "folder-panel")]
pub fn field(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.bg_surface)),
        border: Border {
            color: t.border,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..container::Style::default()
    }
}

/// A text input whose frame is drawn by [`field`].
#[cfg(feature = "folder-panel")]
pub fn bare_input(
    theme: &Theme,
    _status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    let t = tokens(theme);
    iced::widget::text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: t.text_secondary,
        placeholder: t.text_secondary,
        value: t.text_primary,
        selection: with_alpha(t.accent, 0.4),
    }
}

/// Green text for a positive status (e.g. "up to date").
#[cfg(feature = "update-check")]
pub fn success_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().success),
    }
}

/// Multiply a color's alpha, for fading a subtree iced can't fade directly.
pub fn fade(color: Color, opacity: f32) -> Color {
    Color {
        a: color.a * opacity,
        ..color
    }
}

fn fade_background(bg: Background, opacity: f32) -> Background {
    match bg {
        Background::Color(c) => Background::Color(fade(c, opacity)),
        other => other,
    }
}

/// A container style faded to `opacity`.
pub fn faded_container(mut s: container::Style, opacity: f32) -> container::Style {
    s.background = s.background.map(|bg| fade_background(bg, opacity));
    s.border.color = fade(s.border.color, opacity);
    s.shadow.color = fade(s.shadow.color, opacity);
    s.text_color = s.text_color.map(|c| fade(c, opacity));
    s
}

/// A button style faded to `opacity`.
pub fn faded_button(mut s: button::Style, opacity: f32) -> button::Style {
    s.background = s.background.map(|bg| fade_background(bg, opacity));
    s.text_color = fade(s.text_color, opacity);
    s.border.color = fade(s.border.color, opacity);
    s
}

/// A slider style faded to `opacity`.
pub fn faded_slider(mut s: slider::Style, opacity: f32) -> slider::Style {
    s.rail.backgrounds.0 = fade_background(s.rail.backgrounds.0, opacity);
    s.rail.backgrounds.1 = fade_background(s.rail.backgrounds.1, opacity);
    s.rail.border.color = fade(s.rail.border.color, opacity);
    s.handle.background = fade_background(s.handle.background, opacity);
    s.handle.border_color = fade(s.handle.border_color, opacity);
    s
}

/// Menu selection checkmark: accent when selected, invisible otherwise
/// (keeps label alignment identical across items).
pub fn check_indicator(selected: bool) -> impl Fn(&Theme) -> text::Style {
    move |theme| text::Style {
        color: Some(if selected {
            tokens(theme).accent
        } else {
            Color::TRANSPARENT
        }),
    }
}

/// Info toast card.
pub fn toast_info(theme: &Theme) -> container::Style {
    panel(theme)
}

/// Error toast card, a panel with a danger accent border.
pub fn toast_error(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        border: Border {
            color: t.danger,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..panel(theme)
    }
}

/// Menu/context item: flat, full-width, subtle accent wash on hover.
pub fn menu_item(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let background = match status {
        button::Status::Hovered => Some(Background::Color(with_alpha(t.accent, 0.22))),
        button::Status::Pressed => Some(Background::Color(with_alpha(t.accent, 0.32))),
        _ => None,
    };
    button::Style {
        background,
        text_color: if status == button::Status::Disabled {
            with_alpha(t.text_primary, 0.35)
        } else {
            t.text_primary
        },
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Subtle icon button: grey by default, brightens on hover.
pub fn icon_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let (background, text_color) = match status {
        button::Status::Hovered => (Some(with_alpha(t.text_primary, 0.10)), t.text_primary),
        button::Status::Pressed => (Some(with_alpha(t.text_primary, 0.16)), t.text_primary),
        _ => (None, t.text_secondary),
    };
    button::Style {
        background: background.map(Background::Color),
        text_color,
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Inline accent link: borderless, accent text, faint wash on hover.
pub fn link_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let background = match status {
        button::Status::Hovered => Some(Background::Color(with_alpha(t.accent, 0.12))),
        button::Status::Pressed => Some(Background::Color(with_alpha(t.accent, 0.18))),
        _ => None,
    };
    button::Style {
        background,
        text_color: t.accent,
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// A button for an action: normal text on an accent tint. Without the tint, it
/// is disabled.
pub fn tinted_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let (background, text_color) = match status {
        button::Status::Active => (with_alpha(t.accent, 0.22), t.text_primary),
        button::Status::Hovered => (with_alpha(t.accent, 0.32), t.text_primary),
        button::Status::Pressed => (with_alpha(t.accent, 0.42), t.text_primary),
        button::Status::Disabled => (
            with_alpha(t.text_primary, 0.06),
            with_alpha(t.text_primary, 0.35),
        ),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Menu-bar tab: transparent by default, subtle highlight on hover.
pub fn menu_tab(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let background = match status {
        button::Status::Hovered => Some(Background::Color(with_alpha(t.text_primary, 0.08))),
        button::Status::Pressed => Some(Background::Color(with_alpha(t.text_primary, 0.14))),
        _ => None,
    };
    button::Style {
        background,
        text_color: if status == button::Status::Disabled {
            with_alpha(t.text_primary, 0.35)
        } else {
            t.text_primary
        },
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Menu-bar tab whose dropdown is currently open.
pub fn menu_tab_active(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let alpha = match status {
        button::Status::Pressed => 0.18,
        _ => 0.12,
    };
    button::Style {
        background: Some(Background::Color(with_alpha(t.text_primary, alpha))),
        text_color: t.text_primary,
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Empty filmstrip cell awaiting its thumbnail.
pub fn thumb_placeholder(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(with_alpha(t.text_primary, 0.06))),
        border: Border {
            radius: 3.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// Filmstrip thumbnail for the current image, accent border.
pub fn thumb_current(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let bg_alpha = match status {
        button::Status::Hovered | button::Status::Pressed => 0.30,
        _ => 0.12,
    };
    button::Style {
        background: Some(Background::Color(with_alpha(t.accent, bg_alpha))),
        border: Border {
            color: t.accent,
            width: 3.0,
            radius: 4.0.into(),
        },
        ..button::Style::default()
    }
}

/// [`thumb_current`] while another thumbnail is marked.
pub fn thumb_current_dimmed(theme: &Theme, _status: button::Status) -> button::Style {
    let mut style = thumb_current(theme, button::Status::Active);
    style.background = None;
    style.border.color = with_alpha(style.border.color, DIMMED);
    style
}

/// [`thumb`] without its hover border, while a thumbnail is marked.
pub fn thumb_still(theme: &Theme, _status: button::Status) -> button::Style {
    thumb(theme, button::Status::Active)
}

/// Opacity of the other thumbnails while one is marked: faint enough to stand
/// back at a glance, and still recognizable.
pub const DIMMED: f32 = 0.35;

/// Laid over the marked thumbnail to brighten it.
pub fn thumb_light(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(with_alpha(Color::WHITE, 0.25))),
        ..container::Style::default()
    }
}

/// Filmstrip thumbnail for other images, border appears on hover.
pub fn thumb(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    match status {
        button::Status::Hovered => button::Style {
            background: Some(Background::Color(with_alpha(t.text_primary, 0.10))),
            border: Border {
                color: with_alpha(t.text_primary, 0.55),
                width: 3.0,
                radius: 4.0.into(),
            },
            ..button::Style::default()
        },
        button::Status::Pressed => button::Style {
            background: Some(Background::Color(with_alpha(t.text_primary, 0.16))),
            border: Border {
                color: t.text_primary,
                width: 3.0,
                radius: 4.0.into(),
            },
            ..button::Style::default()
        },
        _ => button::Style {
            background: None,
            border: Border {
                color: Color::TRANSPARENT,
                width: 3.0,
                radius: 4.0.into(),
            },
            ..button::Style::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [button::Status; 4] = [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ];

    #[test]
    fn dark_is_darker_than_light() {
        assert!(tokens(&dark()).bg_base.r < tokens(&light()).bg_base.r);
    }

    #[test]
    fn panel_is_elevated_with_a_border() {
        let s = panel(&dark());
        assert!(s.background.is_some());
        assert!(s.border.width > 0.0);
    }

    #[test]
    fn menu_item_washes_only_when_interacted() {
        let t = dark();
        assert!(menu_item(&t, button::Status::Active).background.is_none());
        assert!(menu_item(&t, button::Status::Hovered).background.is_some());
        assert!(menu_item(&t, button::Status::Pressed).background.is_some());
        assert!(
            menu_item(&t, button::Status::Disabled).text_color.a
                < menu_item(&t, button::Status::Active).text_color.a
        );
    }

    #[test]
    fn icon_button_dims_until_hovered() {
        let t = dark();
        let idle = icon_button(&t, button::Status::Active);
        let hot = icon_button(&t, button::Status::Hovered);
        assert!(idle.background.is_none());
        assert!(hot.background.is_some());
        assert_ne!(idle.text_color, hot.text_color);
    }

    /// The background and the text of a tinted button as they look on a panel.
    fn tinted_on_panel(theme: &Theme, status: button::Status) -> [Color; 2] {
        let over = |top: Color, below: Color| {
            let mix = |top_channel, below| top_channel * top.a + below * (1.0 - top.a);
            Color::from_rgb(
                mix(top.r, below.r),
                mix(top.g, below.g),
                mix(top.b, below.b),
            )
        };
        let style = tinted_button(theme, status);
        let Some(Background::Color(background)) = style.background else {
            panic!("a tinted button has a color behind its text");
        };
        let background = over(background, tokens(theme).bg_elevated);
        [background, over(style.text_color, background)]
    }

    #[test]
    fn a_tinted_button_is_readable_and_reacts() {
        for theme in [dark(), light()] {
            let mut blue = 0.0;
            for status in &STATES[..3] {
                let [background, text] = tinted_on_panel(&theme, *status);
                // https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio
                let [a, b] = [background, text].map(Color::relative_luminance);
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast >= 4.5, "{status:?}: {contrast}");
                let tint = background.b - background.r;
                assert!(tint > blue + 0.02, "{status:?}: {tint}");
                blue = tint;
            }
        }
    }

    #[test]
    fn a_disabled_tinted_button_has_no_blue() {
        for theme in [dark(), light()] {
            // Greys here lean towards blue by 4 of 255.
            for color in tinted_on_panel(&theme, button::Status::Disabled) {
                assert!((color.b - color.r).abs() < 0.02, "{color:?}");
            }
            let [active, _] = tinted_on_panel(&theme, button::Status::Active);
            assert!(active.b - active.r > 0.1, "{active:?}");
        }
    }

    #[test]
    fn check_indicator_visible_only_when_selected() {
        let t = dark();
        assert_eq!(check_indicator(true)(&t).color.unwrap(), tokens(&t).accent);
        assert_eq!(
            check_indicator(false)(&t).color.unwrap(),
            Color::TRANSPARENT
        );
    }

    #[test]
    fn accent_and_secondary_text_use_their_tokens() {
        let t = light();
        assert_eq!(accent_text(&t).color.unwrap(), tokens(&t).accent);
        assert_eq!(secondary_text(&t).color.unwrap(), tokens(&t).text_secondary);
    }

    #[test]
    fn menu_tab_active_is_always_filled() {
        let t = dark();
        assert!(
            menu_tab_active(&t, button::Status::Active)
                .background
                .is_some()
        );
        assert!(menu_tab(&t, button::Status::Active).background.is_none());
    }

    #[test]
    fn every_style_builds_for_every_status() {
        for theme in [dark(), light()] {
            let _ = surface(&theme);
            let _ = toast_info(&theme);
            let _ = toast_error(&theme);
            let _ = thumb_placeholder(&theme);
            for status in STATES {
                let _ = menu_item(&theme, status);
                let _ = menu_tab(&theme, status);
                let _ = menu_tab_active(&theme, status);
                let _ = icon_button(&theme, status);
                let _ = thumb(&theme, status);
                let _ = thumb_current(&theme, status);
            }
        }
    }

    #[test]
    fn fade_multiplies_alpha_and_keeps_hue() {
        let c = Color {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            a: 0.8,
        };
        assert!((fade(c, 0.5).a - 0.4).abs() < 1e-6);
        assert_eq!(fade(c, 0.0).a, 0.0);
        assert_eq!(fade(c, 0.5).r, c.r);
    }

    #[test]
    fn faded_styles_drop_their_alpha() {
        let t = dark();
        let half = faded_container(panel(&t), 0.5);
        match half.background {
            Some(Background::Color(c)) => assert!(c.a < 1.0),
            _ => panic!("panel should have a color background"),
        }
        let _ = faded_button(menu_item(&t, button::Status::Active), 0.5);

        let style = slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(Color::WHITE),
                    Background::Color(Color::WHITE),
                ),
                width: 2.0,
                border: Border::default(),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 6.0 },
                background: Background::Color(Color::WHITE),
                border_width: 1.0,
                border_color: Color::WHITE,
            },
        };
        let faded = faded_slider(style, 0.25);
        match faded.rail.backgrounds.0 {
            Background::Color(c) => assert!((c.a - 0.25).abs() < 1e-6),
            _ => panic!("expected a color rail"),
        }
    }
}
