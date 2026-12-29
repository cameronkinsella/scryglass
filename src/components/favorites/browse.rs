//! Browsing the favorites as a list, whichever folders they are in.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;

use iced::Task;
use iced::futures::stream::{self, FuturesUnordered};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::time::Instant;

use super::list::{Files, direct, key};
use super::{Message, report_unreadable};
use crate::app::state::{Session, Viewer};
use crate::app::target::Target;
use crate::app::update::media::replace_files_keeping_pending;
use crate::app::update::{
    complete_navigation, fire_resort, open_path, open_viewer, push_toast, resolve_sort,
    sorting_changed,
};
use crate::app::{Message as AppMessage, OpenMessage, Shared, Window};
use crate::components::toasts::ToastKind;
use crate::config::{AppConfig, DisplayConfig};
use crate::i18n::fl;
use crate::media::pipeline::Source;
use crate::nav::Nav;
use crate::paths::same_path;

/// A viewer that shows the favorites instead of a folder.
#[derive(Debug)]
pub struct Browsing {
    /// Tells its messages from those of a list opened earlier.
    opened: Instant,
    /// What the window showed before the list, if anything.
    origin: Option<(Source, PathBuf)>,
    /// The favorites already checked.
    looked_for: Arc<Files>,
    /// Files that were found after the list opened. The next sort adds them.
    arrived: Vec<PathBuf>,
}

/// Whether the window shows the list.
pub(crate) fn is_open(win: &Window) -> bool {
    win.viewer()
        .is_some_and(|viewer| viewer.favorites.is_some())
}

pub(super) fn toggle(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    if is_open(win) {
        return leave(win, shared);
    }
    if cancel(win) {
        return Task::none();
    }
    start(win, shared)
}

/// Stops a list that is still opening. Returns whether there was one.
pub(super) fn cancel(win: &mut Window) -> bool {
    let opening = win.opening_since.is_some() && win.opening_since == win.favorites_opening;
    if opening {
        win.opening_since = None;
    }
    opening
}

fn start(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let files = match shared.favorites.readable() {
        Ok(favorites) => favorites.files().clone(),
        Err(reason) => return report_unreadable(win, shared, reason),
    };
    if files.is_empty() {
        return push_toast(win, shared, ToastKind::Info, fl!("favorites-empty"));
    }
    let opened = Instant::now();
    win.opening_since = Some(opened);
    win.favorites_opening = Some(opened);
    // It is on screen, so it needs no checking.
    let current = current_key(win).and_then(|key| files.get(&key).cloned());
    let display = shared.config.standard.display.clone();
    let batches = existing(files.values().cloned().collect());
    Task::stream(find(opened, files, batches, current, display)).map(AppMessage::Favorites)
}

fn current_key(win: &Window) -> Option<PathBuf> {
    let viewer = win.viewer().filter(|viewer| viewer.is_fs())?;
    Some(key(viewer.nav.current()))
}

/// Reports the first of the `batches`, then the rest as they come.
pub(super) fn find(
    opened: Instant,
    looked_for: Arc<Files>,
    batches: impl Stream<Item = Vec<PathBuf>>,
    current: Option<PathBuf>,
    display: DisplayConfig,
) -> impl Stream<Item = Message> {
    iced::stream::channel(
        1,
        move |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let mut batches = pin!(batches);
            let mut files = batches.next().await.unwrap_or_default();
            files.extend(current.filter(|path| !files.contains(path)));
            let order = display.clone();
            #[cfg(windows)]
            let order = DisplayConfig {
                explorer_sort: false,
                ..order
            };
            let sorted = resolve_sort(
                files.clone(),
                Source::Fs,
                order,
                None,
                None,
                #[cfg(windows)]
                Default::default(),
            );
            let first = Message::Found {
                opened,
                files: sorted.await.map_or(files, |(files, _)| files),
                looked_for,
                display,
            };
            if output.send(first).await.is_err() {
                return;
            }
            while let Some(files) = batches.next().await {
                if output
                    .send(Message::Arrived { opened, files })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        },
    )
}

/// The `files` that are there, in batches. A drive that is gone can take many
/// seconds to say so, so each place is checked on its own and none waits for
/// another.
fn existing(files: Vec<PathBuf>) -> impl Stream<Item = Vec<PathBuf>> + use<> {
    let mut places: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for file in files {
        places.entry(place(&file)).or_default().push(file);
    }
    let check = |(place, mut files): (PathBuf, Vec<PathBuf>)| {
        tokio::task::spawn_blocking(move || {
            // One wait for a drive that is gone, not one for each file.
            if !place.exists() {
                return Vec::new();
            }
            files.retain(|file| AppConfig::is_supported(file) && file.is_file());
            files
        })
    };
    // Started by the stream, since only its worker may start blocking tasks.
    stream::once(async move {
        places
            .into_iter()
            .map(check)
            .collect::<FuturesUnordered<_>>()
    })
    .flatten()
    .ready_chunks(64)
    .map(|found| found.into_iter().flatten().flatten().collect::<Vec<_>>())
    .filter(|files| std::future::ready(!files.is_empty()))
}

/// The top of `path`, deep enough to tell a mounted drive from the system's own.
fn place(path: &Path) -> PathBuf {
    path.components().take(3).collect()
}

pub(super) fn open(
    win: &mut Window,
    shared: &mut Shared,
    opened: Instant,
    files: Vec<PathBuf>,
    looked_for: Arc<Files>,
    sorted_by: &DisplayConfig,
) -> Task<AppMessage> {
    if win.opening_since != Some(opened) {
        return Task::none();
    }
    win.opening_since = None;
    let files = still_listed(shared, files);
    let Some(first) = files.first() else {
        if looked_for == *shared.favorites.files() {
            return push_toast(win, shared, ToastKind::Info, fl!("favorites-missing"));
        }
        return start(win, shared);
    };
    let current = current_key(win);
    let current = files.iter().find(|file| Some(key(file)) == current);
    let at_current = current.is_some();
    let start = current.unwrap_or(first).clone();
    let Ok(nav) = Nav::new(files, &start) else {
        return Task::none();
    };
    let origin = win
        .viewer()
        .map(|viewer| (viewer.source.clone(), viewer.nav.current().to_path_buf()));
    let shown = open_viewer(win, shared, nav, Source::Fs, false, Some(false), None);
    if let Some(viewer) = win.viewer_mut() {
        viewer.resort_to_first = !at_current;
        viewer.favorites = Some(Box::new(Browsing {
            opened,
            origin,
            looked_for,
            arrived: Vec::new(),
        }));
    }
    let sorted = if sorting_changed(sorted_by, &shared.config.standard.display) {
        fire_resort(win, shared)
    } else {
        Task::none()
    };
    Task::batch([shown, sorted, look_for_new(win, shared)])
}

/// The `files` that are favorites by now, which can change while their drives
/// answer.
fn still_listed(shared: &Shared, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let listed = shared.favorites.files();
    let files = files.into_iter();
    files
        .filter_map(|file| listed.get(&key(&file)).cloned())
        .collect()
}

/// Leaves the list at its image from now on, also when files found late sort
/// before it.
pub(crate) fn keep_image(win: &mut Window) {
    if let Some(viewer) = win.viewer_mut()
        && viewer.favorites.is_some()
    {
        viewer.resort_to_first = false;
    }
}

pub(super) fn arrive(
    win: &mut Window,
    shared: &mut Shared,
    opened: Instant,
    files: Vec<PathBuf>,
) -> Task<AppMessage> {
    let browsing = win
        .viewer_mut()
        .and_then(|viewer| viewer.favorites.as_mut());
    let Some(browsing) = browsing.filter(|browsing| browsing.opened == opened) else {
        return Task::none();
    };
    browsing.arrived.extend(still_listed(shared, files));
    fire_resort(win, shared)
}

/// The files a sort of `viewer` should put in order.
pub(crate) fn files_to_sort(viewer: &Viewer) -> Vec<PathBuf> {
    let mut files = viewer.nav.files().to_vec();
    if let Some(browsing) = &viewer.favorites
        && !browsing.arrived.is_empty()
    {
        let mut known: HashSet<_> = files.iter().map(|file| key(file)).collect();
        let new = browsing.arrived.iter().cloned();
        files.extend(new.filter(|file| known.insert(key(file))));
    }
    files
}

/// Checks favorites that were added while the list is open. Removed ones stay
/// until it closes, so a slip is easy to undo.
pub(super) fn look_for_new(win: &mut Window, shared: &Shared) -> Task<AppMessage> {
    let browsing = win
        .viewer_mut()
        .and_then(|viewer| viewer.favorites.as_mut());
    let Some(browsing) = browsing else {
        return Task::none();
    };
    let listed = shared.favorites.files();
    let before = std::mem::replace(&mut browsing.looked_for, listed.clone());
    let new = listed.iter().filter(|(key, _)| !before.contains_key(*key));
    let new: Vec<_> = new.map(|(_, file)| file.clone()).collect();
    if new.is_empty() {
        return Task::none();
    }
    let opened = browsing.opened;
    let found = existing(new);
    Task::stream(found.map(move |files| Message::Arrived { opened, files }))
        .map(AppMessage::Favorites)
}

/// Carries a rename or delete into a list that still shows the old file.
pub(super) fn follow(
    win: &mut Window,
    shared: &mut Shared,
    old: &Path,
    new: Option<&Path>,
) -> Task<AppMessage> {
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(browsing) = viewer.favorites.as_mut() else {
        return Task::none();
    };
    let old = direct(old);
    // A new name can be another spelling of the old one.
    let is_old = |path: &Path| Some(path) != new && same_path(direct(path), &old);
    browsing.arrived.retain(|path| !is_old(path));
    if let Some(new) = new
        && let Some((Source::Fs, image)) = &mut browsing.origin
        && is_old(image)
    {
        *image = new.to_path_buf();
    }
    let shown = is_old(viewer.nav.current());
    let mut files = viewer.nav.files().to_vec();
    // The window that made the change shows it already.
    if let Some(at) = files.iter().position(|path| is_old(path)) {
        match new {
            Some(new) => files[at] = new.to_path_buf(),
            None => drop(files.remove(at)),
        }
    }
    if files.is_empty() {
        win.session = Session::Empty;
        return Task::none();
    }
    let cursor = viewer.nav.cursor().min(files.len() - 1);
    replace_files_keeping_pending(viewer, files);
    let loaded = if shown {
        complete_navigation(win, shared, cursor, true)
    } else {
        Task::none()
    };
    if new.is_some() {
        // The new name may belong somewhere else in the order.
        return Task::batch([loaded, fire_resort(win, shared)]);
    }
    loaded
}

/// Goes back to what the window showed before the list.
pub(super) fn leave(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let Some(browsing) = win.viewer().and_then(|viewer| viewer.favorites.as_ref()) else {
        return Task::none();
    };
    match &browsing.origin {
        None => {
            win.opening_since = None;
            win.session = Session::Empty;
            Task::none()
        }
        Some((Source::Archive(index), entry)) => {
            let Ok(nav) = Nav::new(index.image_entries(), entry) else {
                return Task::none();
            };
            let source = Source::Archive(index.clone());
            win.opening_since = None;
            open_viewer(win, shared, nav, source, false, None, None)
        }
        Some((Source::Fs, image)) => {
            let image = image.clone();
            let opening_since = Instant::now();
            win.opening_since = Some(opening_since);
            let display = shared.config.standard.display.clone();
            let disk = shared.pipeline.disk();
            // A deleted image leaves its folder to go back to.
            let target = async move {
                let kept = image.clone();
                tokio::task::spawn_blocking(move || match image.parent() {
                    Some(folder) if !image.exists() => folder.to_path_buf(),
                    _ => image,
                })
                .await
                .unwrap_or(kept)
            };
            Task::future(target)
                .then(move |path| open_path(path, &display, opening_since, disk.clone()))
                .map(close_if_unreadable)
        }
    }
}

/// Closes the list if there is no folder to go back to.
fn close_if_unreadable(message: AppMessage) -> AppMessage {
    match message {
        AppMessage::Open(OpenMessage::OpenCompleted {
            opening_since,
            result,
        }) if matches!(*result, OpenMessage::DirectoryScanned(_, _, Err(_))) => {
            AppMessage::Open(OpenMessage::OpenCompleted {
                opening_since,
                result: Box::new(OpenMessage::CloseFile),
            })
        }
        other => other,
    }
}

/// Opens the folder of the favorite `target`, at that image.
pub(crate) fn open_folder(
    win: &mut Window,
    shared: &mut Shared,
    target: Target,
) -> Task<AppMessage> {
    if !is_open(win) {
        return Task::none();
    }
    let opening_since = Instant::now();
    win.opening_since = Some(opening_since);
    let display = &shared.config.standard.display;
    open_path(target.path, display, opening_since, shared.pipeline.disk())
}
