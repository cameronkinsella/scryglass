//! UI-facing configuration enums: theme, sort order, zoom mode, and the
//! downscale kernel.

use serde::{Deserialize, Serialize};

use crate::i18n::{LANGUAGES, Language, fl};

/// Which color theme the UI uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeChoice {
    /// Near-black chrome designed for photo viewing.
    #[default]
    Dark,
    /// Bright chrome for well-lit environments.
    Light,
}

/// Which language the interface is in: `"system"` in the file, or a tag from
/// [`LANGUAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum LanguageChoice {
    /// The best match for the system's display language.
    #[default]
    System,
    Fixed(&'static Language),
}

impl LanguageChoice {
    /// Every choice in dropdown order.
    pub fn all() -> Vec<Self> {
        std::iter::once(Self::System)
            .chain(LANGUAGES.iter().map(Self::Fixed))
            .collect()
    }
}

impl TryFrom<String> for LanguageChoice {
    type Error = String;

    fn try_from(tag: String) -> Result<Self, Self::Error> {
        if tag == "system" {
            return Ok(Self::System);
        }
        Language::from_tag(&tag)
            .map(Self::Fixed)
            .ok_or_else(|| format!("unknown language {tag:?}"))
    }
}

impl From<LanguageChoice> for String {
    fn from(choice: LanguageChoice) -> Self {
        match choice {
            LanguageChoice::System => "system".into(),
            LanguageChoice::Fixed(language) => language.tag.into(),
        }
    }
}

/// The name shown in the dropdown.
impl std::fmt::Display for LanguageChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str(&fl!("language-system")),
            Self::Fixed(language) => f.write_str(language.name),
        }
    }
}

/// How the file list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortKey {
    /// Name order matching the platform's file manager. The alias keeps
    /// configs written before the two name sorts were merged.
    #[default]
    #[serde(alias = "NaturalName")]
    Name,
    /// Most recently modified last (or first when descending).
    DateModified,
    /// Smallest first (or largest when descending).
    Size,
}

impl SortKey {
    /// All keys in menu order.
    pub const ALL: &'static [SortKey] = &[SortKey::Name, SortKey::DateModified, SortKey::Size];

    /// Human-readable label for menu display.
    pub fn label(self) -> String {
        match self {
            SortKey::Name => fl!("sort-name"),
            SortKey::DateModified => fl!("sort-date-modified"),
            SortKey::Size => fl!("sort-size"),
        }
    }
}

/// How the image zoom level is determined when opening/navigating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ZoomMode {
    /// 100% if it fits, shrink to fit if too large. Never scale up.
    #[default]
    Auto,
    /// Same initial rules as Auto, but zoom is preserved across navigation.
    LockZoomRatio,
    /// Scale until the image width fills the window width.
    ScaleToWidth,
    /// Scale until the image height fills the window height.
    ScaleToHeight,
    /// Scale until the image fits entirely (no overflow on either axis).
    ScaleToFit,
    /// Scale until both axes fill the window (may overflow one axis).
    ScaleToFill,
}

impl ZoomMode {
    /// All modes in menu order.
    pub const ALL: &'static [ZoomMode] = &[
        ZoomMode::Auto,
        ZoomMode::LockZoomRatio,
        ZoomMode::ScaleToWidth,
        ZoomMode::ScaleToHeight,
        ZoomMode::ScaleToFit,
        ZoomMode::ScaleToFill,
    ];

    /// Human-readable label for menu display.
    pub fn label(self) -> String {
        match self {
            ZoomMode::Auto => fl!("zoom-auto"),
            ZoomMode::LockZoomRatio => fl!("zoom-lock-ratio"),
            ZoomMode::ScaleToWidth => fl!("zoom-to-width"),
            ZoomMode::ScaleToHeight => fl!("zoom-to-height"),
            ZoomMode::ScaleToFit => fl!("zoom-to-fit"),
            ZoomMode::ScaleToFill => fl!("zoom-to-fill"),
        }
    }
}

/// Kernel used to shrink a still or animation to fit. All fix the aliasing a plain
/// bilinear tap leaves on heavy minification. They differ only in sharpness and
/// whether they ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DownscaleKernel {
    /// One bilinear tap (fastest, softens and aliases when shrunk past ~2x).
    Bilinear,
    /// Balanced cubic that never rings: the safe default for mixed content.
    #[default]
    Mitchell,
    /// Sharper cubic with a small overshoot (mild ringing).
    CatmullRom,
    /// Sharpest, with visible ringing. Best on clean photographic detail.
    Lanczos3,
}

impl DownscaleKernel {
    /// The shader's kernel selector (`flags.y`) and Mitchell-Netravali `(B, C)`.
    /// The cubics share one selector and differ only by `(B, C)`; Lanczos ignores it.
    pub fn shader_params(self) -> (u32, [f32; 2]) {
        match self {
            DownscaleKernel::Bilinear => (0, [0.0, 0.0]),
            DownscaleKernel::Mitchell => (1, [1.0 / 3.0, 1.0 / 3.0]),
            DownscaleKernel::CatmullRom => (1, [0.0, 0.5]),
            DownscaleKernel::Lanczos3 => (2, [0.0, 0.0]),
        }
    }

    /// Round-trip as a small integer, so the live kernel can ride an atomic from
    /// the display draw to the off-thread view-res render.
    pub fn to_u8(self) -> u8 {
        match self {
            DownscaleKernel::Bilinear => 0,
            DownscaleKernel::Mitchell => 1,
            DownscaleKernel::CatmullRom => 2,
            DownscaleKernel::Lanczos3 => 3,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => DownscaleKernel::Bilinear,
            2 => DownscaleKernel::CatmullRom,
            3 => DownscaleKernel::Lanczos3,
            _ => DownscaleKernel::Mitchell,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, DisplayConfig, StandardConfig};

    #[test]
    fn default_theme_is_dark() {
        assert_eq!(
            AppConfig::default().standard.display.theme,
            ThemeChoice::Dark
        );
    }

    #[test]
    fn every_language_choice_survives_a_save() {
        for language in LanguageChoice::all() {
            let mut cfg = AppConfig::default();
            cfg.standard.display.language = language;
            assert_eq!(AppConfig::from_toml(&cfg.to_toml()), cfg);
        }
    }

    #[test]
    fn a_config_without_a_language_follows_the_system() {
        let cfg = AppConfig::from_toml("[standard.display]\n");
        assert_eq!(cfg.standard.display.language, LanguageChoice::System);
    }

    #[test]
    fn an_unknown_language_is_reported() {
        assert!(AppConfig::try_from_toml("[standard.display]\nlanguage = \"xx\"\n").is_err());
    }

    #[test]
    fn old_natural_name_sort_value_still_parses() {
        let cfg = AppConfig::from_toml("[standard.display]\nsort_key = \"NaturalName\"\n");
        assert_eq!(cfg.standard.display.sort_key, SortKey::Name);
    }

    #[test]
    fn zoom_mode_serializes_as_readable_name() {
        let cfg = AppConfig {
            standard: StandardConfig {
                display: DisplayConfig {
                    zoom_mode: ZoomMode::LockZoomRatio,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(cfg.to_toml().contains("LockZoomRatio"));
    }
}
