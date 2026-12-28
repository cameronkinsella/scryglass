//! Settings of the folder panel.

use serde::{Deserialize, Serialize};

/// Off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FolderPanelConfig {
    /// Offer the panel.
    pub enabled: bool,
    /// List what the system hides, too.
    pub show_hidden: bool,
}
