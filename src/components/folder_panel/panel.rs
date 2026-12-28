//! What the open panel shows: one folder, the filter, and the selected row.

use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;
use iced::task::Handle;
use iced::time::Instant;

use super::reader::{self, Entry, Scope};
use super::{Message, places};
use crate::paths::same_path;

pub(super) const ROW_HEIGHT: f32 = 34.0;
pub(super) const ROW_GAP: f32 = 2.0;
/// From the top of one row to the top of the next.
pub(super) const ROW_STEP: f32 = ROW_HEIGHT + ROW_GAP;

/// Rows built past each end of the visible ones, so a quick scroll doesn't
/// show a gap.
const OVERSCAN: usize = 8;

/// The height of this many rows, with the gaps between them.
pub(super) fn rows_height(rows: usize) -> f32 {
    (rows as f32 * ROW_STEP - ROW_GAP).max(0.0)
}

#[derive(Debug)]
pub(super) enum Listing {
    Reading {
        since: Instant,
        /// Stops the read when dropped.
        _read: Handle,
    },
    Ready(Arc<[Entry]>),
    Failed(String),
}

#[derive(Debug)]
pub(super) struct Panel {
    pub dir: PathBuf,
    pub listing: Listing,
    pub filter: String,
    /// The entries that pass the filter, as indexes into the listing.
    pub rows: Vec<usize>,
    /// An index into `rows`.
    pub selected: usize,
    pub scroll: f32,
    /// How many rows the last listing had, to hold the panel's height during
    /// a read.
    pub last_rows: usize,
    /// The entry to select once the listing arrives.
    target: Option<OsString>,
    /// The listings looked through on the way down, so going back up is
    /// instant. Each is the parent of the next.
    above: Vec<(PathBuf, Arc<[Entry]>)>,
    scope: Scope,
}

impl Panel {
    /// Open on `dir`, with the entry called `target` selected.
    pub fn open(
        dir: PathBuf,
        target: Option<OsString>,
        show_hidden: bool,
    ) -> (Self, Task<Message>) {
        let scope = Scope {
            show_hidden,
            #[cfg(windows)]
            server: places::server_of(&dir),
        };
        let (task, listing) = start_read(&dir, &scope);
        let panel = Self {
            dir,
            listing,
            filter: String::new(),
            rows: Vec::new(),
            selected: 0,
            scroll: 0.0,
            last_rows: 0,
            target,
            above: Vec::new(),
            scope,
        };
        (panel, task)
    }

    pub fn entries(&self) -> &[Entry] {
        match &self.listing {
            Listing::Ready(entries) => entries,
            _ => &[],
        }
    }

    pub fn entry(&self, row: usize) -> Option<&Entry> {
        self.entries().get(*self.rows.get(row)?)
    }

    pub fn path(&self, row: usize) -> Option<PathBuf> {
        Some(self.dir.join(&self.entry(row)?.name))
    }

    /// Take in a finished read, unless the panel has moved on.
    pub fn listed(&mut self, dir: &Path, result: Result<Arc<[Entry]>, String>) {
        if self.dir != dir || !matches!(self.listing, Listing::Reading { .. }) {
            return;
        }
        match result {
            Ok(entries) => self.show(entries),
            Err(reason) => self.listing = Listing::Failed(reason),
        }
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.filter_rows();
    }

    pub fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn select_next(&mut self) {
        self.selected = (self.selected + 1).min(self.rows.len().saturating_sub(1));
    }

    /// Show the folder at `row`. Archives stay closed.
    pub fn look_into(&mut self, row: usize) -> Task<Message> {
        let Some(entry) = self.entry(row).filter(|entry| !entry.is_archive) else {
            return Task::none();
        };
        let inside = self.dir.join(&entry.name);
        if let Listing::Ready(entries) = &self.listing {
            self.above.push((self.dir.clone(), entries.clone()));
        }
        self.go(inside, None)
    }

    /// Show the level above, with this folder selected.
    pub fn go_up(&mut self) -> Task<Message> {
        match places::parent(&self.dir) {
            Some(parent) => self.go_up_to(parent),
            None => Task::none(),
        }
    }

    /// Show `dir`, a level above this one, with the entry that leads back down
    /// selected.
    pub fn go_up_to(&mut self, dir: PathBuf) -> Task<Message> {
        let mut levels = places::ancestors(&self.dir);
        let Some(left) = levels.find(|level| places::parent(level).as_ref() == Some(&dir)) else {
            return Task::none();
        };
        let left = places::entry_name(&left);
        let Some(index) = self.above.iter().position(|(above, _)| *above == dir) else {
            self.above.clear();
            return self.go(dir, Some(left));
        };
        let (_, entries) = self.above.swap_remove(index);
        self.above.truncate(index);
        self.dir = dir;
        self.target = Some(left);
        self.filter.clear();
        self.show(entries);
        Task::none()
    }

    fn go(&mut self, dir: PathBuf, target: Option<OsString>) -> Task<Message> {
        let (task, listing) = start_read(&dir, &self.scope);
        self.dir = dir;
        self.listing = listing;
        self.target = target;
        self.last_rows = self.rows.len();
        self.filter.clear();
        self.rows.clear();
        self.selected = 0;
        task
    }

    fn show(&mut self, entries: Arc<[Entry]>) {
        self.listing = Listing::Ready(entries);
        self.filter_rows();
        if let Some(target) = self.target.take() {
            let name = |&index: &usize| self.entries()[index].name.as_os_str();
            self.selected = self
                .rows
                .iter()
                .position(|index| same_path(name(index), &target))
                .unwrap_or(0);
        }
    }

    fn filter_rows(&mut self) {
        let filter = self.filter.to_lowercase();
        let words: Vec<&str> = filter.split_whitespace().collect();
        let entries = self.entries().iter().enumerate();
        self.rows = entries
            .filter(|(_, entry)| entry.matches(&words))
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        self.scroll = 0.0;
    }

    /// The rows to build for a list `height` tall.
    pub fn visible_rows(&self, height: f32) -> Range<usize> {
        let len = self.rows.len();
        // The filter can shorten the list under an old offset.
        let first = ((self.scroll / ROW_STEP).max(0.0) as usize).min(len);
        let count = (height / ROW_STEP).ceil() as usize + 1;
        first.saturating_sub(OVERSCAN)..(first + count + OVERSCAN).min(len)
    }

    /// The smallest scroll that shows the whole selected row.
    pub fn scroll_to_selected(&self, height: f32) -> f32 {
        let top = self.selected as f32 * ROW_STEP;
        let end = (rows_height(self.rows.len()) - height).max(0.0);
        self.scroll
            .min(top)
            .max(top + ROW_HEIGHT - height)
            .clamp(0.0, end)
    }
}

fn start_read(dir: &Path, scope: &Scope) -> (Task<Message>, Listing) {
    let scope = scope.clone();
    let list = move |dir: &Path, wanted: &dyn Fn() -> bool| reader::list(dir, &scope, wanted);
    let (task, read) = reader::read(dir.to_path_buf(), reader::turn(dir), list);
    let since = Instant::now();
    (task, Listing::Reading { since, _read: read })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(names: &[&str]) -> Arc<[Entry]> {
        let entry = |name: &&str| Entry::new(name.into(), name.ends_with(".zip"));
        names.iter().map(entry).collect()
    }

    fn panel(dir: &str, names: &[&str]) -> Panel {
        let (mut panel, _) = Panel::open(dir.into(), None, false);
        panel.listed(Path::new(dir), Ok(listing(names)));
        panel
    }

    fn shown(panel: &Panel) -> Vec<String> {
        let name = |row| panel.entry(row).unwrap().name.to_str().unwrap().to_owned();
        (0..panel.rows.len()).map(name).collect()
    }

    fn selected(panel: &Panel) -> Option<&str> {
        panel.entry(panel.selected)?.name.to_str()
    }

    #[test]
    fn the_first_row_is_selected() {
        assert_eq!(selected(&panel("pics", &["a", "b.zip"])), Some("a"));
        assert_eq!(selected(&panel("pics", &[])), None);
    }

    #[test]
    fn selection_stops_at_both_ends() {
        let mut panel = panel("pics", &["a", "b", "c"]);
        panel.select_previous();
        assert_eq!(selected(&panel), Some("a"));
        for _ in 0..5 {
            panel.select_next();
        }
        assert_eq!(selected(&panel), Some("c"));
    }

    #[test]
    fn moving_in_an_empty_folder_does_nothing() {
        let mut panel = panel("pics", &[]);
        panel.select_next();
        panel.select_previous();
        assert_eq!(panel.selected, 0);
        assert_eq!(panel.path(0), None);
    }

    #[test]
    fn typing_filters_and_selects_the_first_match() {
        let mut panel = panel("pics", &["Drone", "Ferry 04.zip", "Ferry 40.zip"]);
        panel.select_next();
        panel.select_next();
        panel.set_filter("FERRY 4".into());
        assert_eq!(shown(&panel), ["Ferry 04.zip", "Ferry 40.zip"]);
        assert_eq!(selected(&panel), Some("Ferry 04.zip"));
        panel.set_filter("nothing".into());
        assert_eq!(selected(&panel), None);
        panel.set_filter(String::new());
        assert_eq!(shown(&panel).len(), 3);
    }

    #[test]
    fn a_filter_typed_during_a_read_applies_to_its_result() {
        let (mut panel, _) = Panel::open("pics".into(), None, false);
        panel.set_filter("b".into());
        panel.listed(Path::new("pics"), Ok(listing(&["a", "b"])));
        assert_eq!(shown(&panel), ["b"]);
    }

    #[test]
    fn looking_inside_and_back_needs_no_second_read() {
        let mut panel = panel("pics", &["a", "b"]);
        panel.select_next();
        panel.set_filter("b".into());
        let _ = panel.look_into(0);
        assert_eq!(panel.dir, Path::new("pics").join("b"));
        assert!(panel.filter.is_empty());
        assert!(matches!(panel.listing, Listing::Reading { .. }));

        // Even before the folder has been read.
        let _ = panel.go_up();
        assert_eq!(panel.dir, Path::new("pics"));
        assert_eq!(shown(&panel), ["a", "b"]);
        assert_eq!(selected(&panel), Some("b"));
    }

    #[test]
    fn going_up_reads_the_parent_and_selects_where_it_came_from() {
        let mut panel = panel("trips/iceland", &["a"]);
        let _ = panel.go_up();
        assert_eq!(panel.dir, Path::new("trips"));
        panel.listed(Path::new("trips"), Ok(listing(&["alps", "iceland"])));
        assert_eq!(selected(&panel), Some("iceland"));
    }

    #[test]
    fn going_up_several_levels_selects_the_way_back_down() {
        let mut panel = panel("a/b/c/d", &["e"]);
        let _ = panel.go_up_to("a".into());
        assert_eq!(panel.dir, Path::new("a"));
        panel.listed(Path::new("a"), Ok(listing(&["aa", "b"])));
        assert_eq!(selected(&panel), Some("b"));

        // Listings from the way down are still there, also for the next step.
        for (dir, inside) in [("a/b", ["c"]), ("a/b/c", ["d"])] {
            let _ = panel.look_into(panel.selected);
            panel.listed(Path::new(dir), Ok(listing(&inside)));
        }
        let _ = panel.go_up_to("a".into());
        assert_eq!(shown(&panel), ["aa", "b"]);
        assert_eq!(selected(&panel), Some("b"));
        let _ = panel.look_into(panel.selected);
        let _ = panel.go_up();
        assert_eq!(shown(&panel), ["aa", "b"]);
    }

    #[test]
    fn only_folders_above_can_be_gone_up_to() {
        let mut panel = panel("a/b", &["c"]);
        for elsewhere in ["a/b", "a/x", "a/b/c"] {
            let _ = panel.go_up_to(elsewhere.into());
            assert_eq!(panel.dir, Path::new("a/b"));
            assert_eq!(shown(&panel), ["c"]);
        }
    }

    #[test]
    fn a_target_that_is_gone_selects_the_first_row() {
        let (mut panel, _) = Panel::open("pics".into(), Some("gone.zip".into()), false);
        panel.listed(Path::new("pics"), Ok(listing(&["a", "b"])));
        assert_eq!(selected(&panel), Some("a"));
    }

    #[cfg(not(windows))]
    #[test]
    fn nothing_is_above_the_root() {
        let mut panel = panel("/", &["a"]);
        let _ = panel.go_up();
        assert_eq!(panel.dir, Path::new("/"));
        assert_eq!(shown(&panel), ["a"]);
    }

    #[cfg(windows)]
    #[test]
    fn going_up_ends_at_the_drives() {
        let drives = ["C:\\", "D:\\", r"\\nas"];
        for (dir, above) in [
            (r"D:\", vec![("", "D:\\")]),
            (r"\\NAS\art", vec![(r"\\NAS", "art"), ("", r"\\nas")]),
        ] {
            let mut panel = panel(dir, &["a"]);
            for (above, left) in above {
                let _ = panel.go_up();
                assert_eq!(panel.dir, Path::new(above));
                let names: &[&str] = if above.is_empty() { &drives } else { &["art"] };
                panel.listed(Path::new(above), Ok(listing(names)));
                assert_eq!(selected(&panel), Some(left));
            }
            let _ = panel.go_up();
            assert_eq!(shown(&panel), drives);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_server_that_failed_can_be_left_and_picked_again() {
        let server = Path::new(r"\\nas");
        let mut panel = panel("", &["C:\\", r"\\nas"]);
        for _ in 0..2 {
            let _ = panel.look_into(1);
            assert_eq!(panel.dir, server);
            assert!(matches!(panel.listing, Listing::Reading { .. }));
            panel.listed(server, Err("asleep".into()));
            assert!(matches!(panel.listing, Listing::Failed(_)));
            let _ = panel.go_up();
            assert_eq!(selected(&panel), Some(r"\\nas"));
        }
    }

    #[test]
    fn archives_have_no_inside() {
        let mut panel = panel("pics", &["a.zip"]);
        let _ = panel.look_into(0);
        assert_eq!(panel.dir, Path::new("pics"));
    }

    #[test]
    fn late_results_of_other_folders_are_ignored() {
        let mut panel = panel("pics", &["a"]);
        let _ = panel.look_into(0);
        panel.listed(Path::new("pics"), Ok(listing(&["x", "y"])));
        assert!(matches!(panel.listing, Listing::Reading { .. }));
        // Nor does a second result replace the first.
        let inside = Path::new("pics").join("a");
        panel.listed(&inside, Ok(listing(&["b"])));
        panel.listed(&inside, Err("late".into()));
        assert_eq!(shown(&panel), ["b"]);
    }

    #[test]
    fn a_folder_that_cannot_be_read_can_still_be_left() {
        let mut panel = panel("pics", &["locked"]);
        let _ = panel.look_into(0);
        let inside = Path::new("pics").join("locked");
        panel.listed(&inside, Err("denied".into()));
        assert!(matches!(&panel.listing, Listing::Failed(reason) if reason == "denied"));
        assert_eq!(selected(&panel), None);
        let _ = panel.go_up();
        assert_eq!(selected(&panel), Some("locked"));
    }

    #[test]
    fn ten_thousand_rows_build_only_a_screenful() {
        let names: Vec<String> = (0..10_000).map(|i| i.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut panel = panel("pics", &names);
        let height = rows_height(8);
        panel.scroll = 5000.0 * ROW_STEP;
        let rows = panel.visible_rows(height);
        assert!(rows.start <= 5000 && rows.end >= 5009, "{rows:?}");
        assert!(rows.len() < 40, "{rows:?}");
        panel.set_filter("9999".into());
        assert_eq!(panel.visible_rows(height), 0..1);
    }

    #[test]
    fn scrolling_moves_only_as_far_as_the_selected_row() {
        let mut panel = panel("pics", &["row"; 20]);
        let height = rows_height(5);
        let at = |panel: &mut Panel, selected, scroll| {
            (panel.selected, panel.scroll) = (selected, scroll * ROW_STEP);
            panel.scroll_to_selected(height) / ROW_STEP
        };
        assert_eq!(at(&mut panel, 3, 0.0), 0.0);
        assert_eq!(at(&mut panel, 5, 0.0), 1.0);
        assert_eq!(at(&mut panel, 2, 6.0), 2.0);
        assert_eq!(at(&mut panel, 19, 0.0), 15.0);
        // An offset past the end comes back into range.
        assert_eq!(at(&mut panel, 19, 40.0), 15.0);
    }
}
