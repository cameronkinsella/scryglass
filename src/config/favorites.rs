//! Settings of the favorites list, whose files are kept in `favorites.toml`.

use serde::{Deserialize, Serialize};

/// Off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FavoritesConfig {
    /// Offer favorites.
    pub enabled: bool,
}
