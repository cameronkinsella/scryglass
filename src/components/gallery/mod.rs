//! The folder as rows of photos, scrolled vertically.

mod layout;
mod motion;
mod widget;

use std::time::Duration;

/// How long the pointer rests on a photo before it plays.
const HOVER_DELAY: Duration = Duration::from_millis(500);
