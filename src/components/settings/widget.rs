//! Settings dialog: the persisted knobs that don't have a menu home.

use iced::widget::{button, column, container, pick_list, row, rule, toggler};
use iced::{Element, Length};

use crate::app::SettingsMessage;
use crate::config::{AppConfig, LanguageChoice};
use crate::i18n::{fl, font};
use crate::ui::{
    ACTION_PADDING, ButtonKind, fit_labels, format_file_size, text, text_button, text_width, theme,
};

/// Whether the gallery can save copies next to the thumbnails.
pub(super) fn has_gallery(config: &AppConfig) -> bool {
    cfg!(feature = "gallery") && config.advanced.gallery.enabled
}

fn cache_caption(gallery: bool, size: String) -> String {
    if gallery {
        fl!("settings-thumb-gallery-store", size = size)
    } else {
        fl!("settings-thumb-store", size = size)
    }
}

/// What the message says once the cache is empty.
#[cfg(feature = "disk-thumbs")]
pub(super) fn cache_cleared(gallery: bool) -> String {
    if gallery {
        fl!("thumb-gallery-store-cleared")
    } else {
        fl!("thumb-store-cleared")
    }
}

/// Wide enough for the longest row, up to what the smallest window can show.
/// Anything longer wraps.
fn card_width(gallery: bool) -> f32 {
    const PADDING: f32 = 2.0 * 18.0;
    // A switch is twice its size of 15 wide, with a gap of half that.
    const SWITCH: f32 = PADDING + 30.0 + 7.5;
    const BUTTON: f32 = 2.0 * ACTION_PADDING;
    const MAX: f32 = 460.0;

    let switches = [
        fl!("settings-read-only"),
        fl!("settings-confirm-delete"),
        fl!("settings-mouse-nav"),
        fl!("settings-disk-thumbs"),
        fl!("settings-hardware-decode"),
    ];
    let mut width = fit_labels(360.0, SWITCH, 13.0, switches);
    // A caption beside a button. The gap keeps them apart.
    let mut fit_pair = |caption: String, action: String, gap: f32| {
        let action = text_width(&action, 13.0) + BUTTON;
        width = fit_labels(width, PADDING + gap + action, 13.0, [caption]);
    };
    if cfg!(feature = "disk-thumbs") {
        const LONGEST: u64 = 1023 << 20;
        let caption = cache_caption(gallery, format_file_size(LONGEST));
        fit_pair(caption, fl!("settings-thumb-store-clear"), 8.0);
    }
    if cfg!(windows) {
        for (caption, action) in [
            (
                fl!("settings-associations-on"),
                fl!("settings-associations-remove"),
            ),
            (
                fl!("settings-associations-off"),
                fl!("settings-associations-add"),
            ),
        ] {
            fit_pair(caption, action, 8.0);
        }
    }
    if cfg!(feature = "update-check") {
        // The other results sit beside an icon or in a padded link.
        const ICON: f32 = 13.0 + 5.0;
        const LINK: f32 = ICON + 12.0;
        for (result, extra) in [
            (fl!("update-checking"), 0.0),
            (fl!("update-current"), ICON),
            (fl!("update-available", version = "10.10.10"), LINK),
            (fl!("update-failed"), 0.0),
        ] {
            fit_pair(result, fl!("update-check"), 10.0 + extra);
        }
    }
    width.min(MAX)
}

/// Render the settings card.
#[cfg_attr(not(feature = "disk-thumbs"), allow(unused_variables))]
pub fn settings<'a>(
    config: &AppConfig,
    disk_cache_size: Option<u64>,
    associations_registered: bool,
    #[cfg(feature = "update-check")] update_status: Option<&crate::update_check::UpdateStatus>,
) -> Element<'a, SettingsMessage> {
    let switch = |label: String, on: bool, enabled: bool, msg: fn(bool) -> SettingsMessage| {
        toggler(on)
            .label(label)
            .on_toggle_maybe(enabled.then_some(msg))
            .size(15)
            .text_size(13)
            .font(font())
            .width(Length::Fill)
    };

    let stepper = |label: String,
                   value: String,
                   dec: Option<SettingsMessage>,
                   inc: Option<SettingsMessage>| {
        let small = |label: &'static str, msg: Option<SettingsMessage>| {
            text_button(label, ButtonKind::Step).on_press_maybe(msg)
        };
        row![
            text(label).size(13).width(Length::Fill),
            small("−", dec),
            text(value).size(13).width(Length::Fixed(64.0)).center(),
            small("+", inc),
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center)
    };

    let depth = config.standard.browsing.prefetch_depth;

    let mut rows = column![
        row![
            text(fl!("settings-title")).size(16),
            button(container(crate::ui::icons::question_circle().size(16)).center(Length::Fill),)
                .on_press(SettingsMessage::ShowHelp)
                .width(Length::Fixed(26.0))
                .height(Length::Fixed(26.0))
                .padding(0)
                .style(theme::icon_button),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
        row![
            crate::ui::icons::translate().size(15),
            text(fl!("settings-language")).size(13).width(Length::Fill),
            pick_list(
                LanguageChoice::all(),
                Some(config.standard.display.language),
                SettingsMessage::SetLanguage,
            )
            .text_size(13)
            .font(font())
            .padding([3, 10]),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
        rule::horizontal(1),
        switch(
            fl!("settings-read-only"),
            config.standard.files.read_only,
            true,
            |_| SettingsMessage::ToggleReadOnly
        ),
        // Useless while read-only blocks deletion outright, so grey it out then.
        switch(
            fl!("settings-confirm-delete"),
            config.standard.files.confirm_delete,
            !config.standard.files.read_only,
            |_| SettingsMessage::ToggleConfirmDelete,
        ),
        switch(
            fl!("settings-mouse-nav"),
            config.standard.files.mouse_nav,
            true,
            |_| { SettingsMessage::ToggleMouseNav }
        ),
        rule::horizontal(1),
        stepper(
            fl!("settings-prefetch-depth"),
            depth.to_string(),
            (depth > 0).then(|| SettingsMessage::SetPrefetchDepth(depth - 1)),
            (depth < 10).then(|| SettingsMessage::SetPrefetchDepth(depth + 1)),
        ),
    ]
    .spacing(10)
    .padding(18)
    .width(Length::Fixed(card_width(has_gallery(config))));

    #[cfg(feature = "disk-thumbs")]
    {
        rows = rows.push(rule::horizontal(1));
        rows = rows.push(switch(
            fl!("settings-disk-thumbs"),
            config.standard.browsing.disk_thumbs,
            true,
            |_| SettingsMessage::ToggleDiskThumbs,
        ));
        let size_label = disk_cache_size
            .map(format_file_size)
            .unwrap_or_else(|| "…".to_string());
        rows = rows.push(
            row![
                text(cache_caption(has_gallery(config), size_label))
                    .size(13)
                    .width(Length::Fill),
                text_button(fl!("settings-thumb-store-clear"), ButtonKind::Action)
                    .on_press(SettingsMessage::ClearDiskThumbs),
            ]
            .align_y(iced::Alignment::Center),
        );
    }

    #[cfg(feature = "video")]
    {
        rows = rows.push(rule::horizontal(1));
        rows = rows.push(switch(
            fl!("settings-hardware-decode"),
            config.standard.video.hardware_decode,
            true,
            |_| SettingsMessage::ToggleHardwareDecode,
        ));
    }

    // Windows "Open with" needs a one-time per-user registration.
    if cfg!(target_os = "windows") {
        let (caption, action) = if associations_registered {
            (
                fl!("settings-associations-on"),
                fl!("settings-associations-remove"),
            )
        } else {
            (
                fl!("settings-associations-off"),
                fl!("settings-associations-add"),
            )
        };
        rows = rows.push(rule::horizontal(1));
        rows = rows.push(
            row![
                text(caption).size(13).width(Length::Fill),
                text_button(action, ButtonKind::Action)
                    .on_press(SettingsMessage::ToggleFileAssociations),
            ]
            .align_y(iced::Alignment::Center),
        );
    }

    rows = rows.push(rule::horizontal(1));
    rows = rows.push(
        button(text(fl!("settings-advanced")).size(12))
            .on_press(SettingsMessage::OpenAdvanced)
            .padding([2, 6])
            .style(theme::link_button),
    );

    rows = rows.push(rule::horizontal(1));
    rows = rows.push(
        text(concat!("scryglass v", env!("CARGO_PKG_VERSION")))
            .size(11)
            .style(theme::secondary_text),
    );
    #[cfg(feature = "update-check")]
    {
        rows = rows.push(update_section(update_status));
    }

    crate::ui::overlay_card(rows, SettingsMessage::Close)
}

/// A check button with the last result styled inline to its right.
#[cfg(feature = "update-check")]
fn update_section<'a>(
    status: Option<&crate::update_check::UpdateStatus>,
) -> Element<'a, SettingsMessage> {
    use crate::ui::icons;
    use crate::update_check::UpdateStatus;

    let checking = matches!(status, Some(UpdateStatus::Checking));
    let check = text_button(fl!("update-check"), ButtonKind::Action)
        // Disabled mid-check so a double press can't fire two requests.
        .on_press_maybe((!checking).then_some(SettingsMessage::CheckForUpdates));

    let Some(status) = status else {
        return check.into();
    };
    let result: Element<'a, SettingsMessage> = match status {
        UpdateStatus::Checking => text(fl!("update-checking"))
            .size(13)
            .style(theme::secondary_text)
            .into(),
        UpdateStatus::UpToDate => row![
            icons::check_lg().size(13).style(theme::success_text),
            text(fl!("update-current"))
                .size(13)
                .style(theme::success_text),
        ]
        .spacing(5)
        .align_y(iced::Alignment::Center)
        .into(),
        UpdateStatus::Available { version, url } => button(
            row![
                icons::arrow_repeat().size(13),
                text(fl!("update-available", version = version.as_str())).size(13),
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center),
        )
        .on_press(SettingsMessage::OpenReleasePage(url.clone()))
        .padding([2, 6])
        .style(theme::link_button)
        .into(),
        UpdateStatus::Failed => text(fl!("update-failed"))
            .size(13)
            .style(theme::secondary_text)
            .into(),
    };

    row![check, result]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_test::simulator;

    fn card<'a>(disk_cache_size: Option<u64>) -> Element<'a, SettingsMessage> {
        card_with(&AppConfig::default(), disk_cache_size)
    }

    fn card_with<'a>(
        config: &AppConfig,
        disk_cache_size: Option<u64>,
    ) -> Element<'a, SettingsMessage> {
        settings(
            config,
            disk_cache_size,
            false,
            #[cfg(feature = "update-check")]
            None,
        )
    }

    #[test]
    fn renders_title_and_steppers() {
        let mut ui = simulator(card(None));
        assert!(ui.find("Settings").is_ok());
        assert!(ui.find("Prefetch depth").is_ok());
    }

    #[test]
    fn the_language_dropdown_offers_the_system_default_and_each_language() {
        let mut ui = simulator(card(None));
        assert!(ui.find("Language").is_ok());
        let choices = LanguageChoice::all();
        assert_eq!(choices[0].to_string(), "System default");
        assert_eq!(choices[1].to_string(), "English");
        assert_eq!(choices.len(), crate::i18n::LANGUAGES.len() + 1);
    }

    // Toggler labels aren't surfaced to `find`, so the disk-thumbs section is
    // checked through its findable cache size.
    #[cfg(all(feature = "disk-thumbs", feature = "gallery"))]
    #[test]
    fn the_cache_size_names_the_gallery_while_it_is_on() {
        let mut ui = simulator(card(Some(2048)));
        assert!(ui.find("Thumbnail and gallery cache: 2.0 KB").is_ok());
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn the_cache_size_names_only_thumbnails_without_the_gallery() {
        let mut config = AppConfig::default();
        config.advanced.gallery.enabled = false;
        let mut ui = simulator(card_with(&config, Some(2048)));
        assert!(ui.find("Thumbnail cache: 2.0 KB").is_ok());
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn clearing_the_cache_names_what_it_held() {
        assert_eq!(cache_cleared(true), "Thumbnail and gallery cache cleared");
        assert_eq!(cache_cleared(false), "Thumbnail cache cleared");
    }

    #[cfg(feature = "disk-thumbs")]
    #[test]
    fn the_cache_size_fits_beside_its_button_in_every_language() {
        for language in crate::i18n::LANGUAGES {
            crate::i18n::set(LanguageChoice::Fixed(language));
            for gallery in [true, false] {
                let caption = cache_caption(gallery, format_file_size(1023 << 20));
                let clear = text_width(&fl!("settings-thumb-store-clear"), 13.0) + 24.0;
                let row = 36.0 + text_width(&caption, 13.0) + clear;
                let card = card_width(gallery);
                assert!(row <= card, "{caption} takes {row} of {card}");
            }
        }
    }

    #[cfg(not(feature = "disk-thumbs"))]
    #[test]
    fn a_build_without_saved_thumbnails_shows_no_cache_size() {
        let mut ui = simulator(card(Some(2048)));
        assert!(ui.find("Thumbnail cache: 2.0 KB").is_err());
        assert!(ui.find("Thumbnail and gallery cache: 2.0 KB").is_err());
    }

    #[cfg(feature = "update-check")]
    #[test]
    fn shows_version_and_check_button() {
        let mut ui = simulator(card(None));
        assert!(
            ui.find(concat!("scryglass v", env!("CARGO_PKG_VERSION")))
                .is_ok()
        );
        assert!(ui.find("Check for updates").is_ok());
    }

    #[cfg(feature = "update-check")]
    #[test]
    fn shows_an_available_update_with_a_link() {
        use crate::update_check::UpdateStatus;
        let status = UpdateStatus::Available {
            version: "9.9.9".into(),
            url: "https://example/release".into(),
        };
        let mut ui = simulator(settings(&AppConfig::default(), None, false, Some(&status)));
        assert!(ui.find("v9.9.9 available").is_ok());
    }
}
