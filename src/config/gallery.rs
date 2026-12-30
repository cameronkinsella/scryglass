//! Gallery settings: row sizes, and how much it keeps in memory and on disk.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::byte_size::ByteSize;
use super::resource::optional_duration_text;

/// The gallery. File only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalleryConfig {
    /// Offer the gallery at all. Needs the `gallery` build feature.
    pub enabled: bool,
    /// Height rows aim for, in logical pixels.
    pub row_height: f32,
    /// How much taller rows of portraits get.
    pub portrait_growth: f32,
    /// What every window's gallery may hold together, in RAM and VRAM.
    pub memory_limit: ByteSize,
    /// What the saved gallery copies may take on disk.
    pub disk_limit: ByteSize,
    /// Free a closed gallery's images after this delay.
    #[serde(with = "optional_duration_text")]
    pub evict_after_close: Option<Duration>,
    /// Free an unfocused window's off-screen gallery images after this delay.
    #[serde(with = "optional_duration_text")]
    pub evict_unfocused: Option<Duration>,
    /// Free a minimized window's gallery images after this delay.
    #[serde(with = "optional_duration_text")]
    pub evict_minimized: Option<Duration>,
}

impl Default for GalleryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            row_height: 200.0,
            portrait_growth: 1.0,
            memory_limit: ByteSize(512_000_000),
            disk_limit: ByteSize(512_000_000),
            evict_after_close: Some(Duration::from_secs(120)),
            evict_unfocused: None,
            evict_minimized: Some(Duration::from_secs(60)),
        }
    }
}

#[cfg(feature = "gallery")]
impl GalleryConfig {
    /// `row_height`, held to the documented range.
    pub fn row_height(&self) -> f32 {
        in_range(self.row_height, 100.0, 400.0, Self::default().row_height)
    }

    /// `portrait_growth`, held to the documented range.
    pub fn portrait_growth(&self) -> f32 {
        in_range(
            self.portrait_growth,
            0.0,
            2.0,
            Self::default().portrait_growth,
        )
    }
}

/// TOML can spell `nan`, which `clamp` would pass through.
#[cfg(feature = "gallery")]
fn in_range(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_nan() {
        default
    } else {
        value.clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn the_defaults_are_the_documented_ones() {
        let toml = toml::to_string(&GalleryConfig::default()).unwrap();
        for line in [
            "enabled = true",
            "row_height = 200.0",
            "portrait_growth = 1.0",
            "memory_limit = \"512MB\"",
            "disk_limit = \"512MB\"",
            "evict_after_close = \"2m\"",
            "evict_unfocused = \"never\"",
            "evict_minimized = \"1m\"",
        ] {
            assert!(toml.contains(line), "{line} is missing from\n{toml}");
        }
    }

    #[test]
    fn whole_numbers_and_never_are_accepted() {
        let config = AppConfig::try_from_toml(
            "[advanced.gallery]\nrow_height = 250\nportrait_growth = 0\n\
             evict_after_close = \"never\"\nevict_unfocused = \"30s\"\n",
        )
        .unwrap()
        .advanced
        .gallery;
        assert_eq!(config.row_height, 250.0);
        assert_eq!(config.portrait_growth, 0.0);
        assert_eq!(config.evict_after_close, None);
        assert_eq!(config.evict_unfocused, Some(Duration::from_secs(30)));
    }

    #[cfg(feature = "gallery")]
    #[test]
    fn out_of_range_rows_are_held_to_the_range() {
        let config = |row_height, portrait_growth| GalleryConfig {
            row_height,
            portrait_growth,
            ..GalleryConfig::default()
        };
        assert_eq!(config(10.0, -1.0).row_height(), 100.0);
        assert_eq!(config(10.0, -1.0).portrait_growth(), 0.0);
        assert_eq!(config(9000.0, 5.0).row_height(), 400.0);
        assert_eq!(config(9000.0, 5.0).portrait_growth(), 2.0);
        assert_eq!(config(f32::NAN, f32::NAN).row_height(), 200.0);
        assert_eq!(config(f32::NAN, f32::NAN).portrait_growth(), 1.0);
    }
}
