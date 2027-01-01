//! The folder as rows of photos, scrolled vertically.

mod layout;
mod motion;
mod state;
mod view;
mod widget;

pub(crate) use state::{Gallery, List, Store};
pub(crate) use view::{toolbar_button, view};

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::futures::{Stream, StreamExt, stream};
use iced::widget::image::Handle;
use iced::{Size, Task};
use tokio::sync::{OwnedSemaphorePermit, oneshot};

use crate::app::state::{Thumb, Viewer};
use crate::app::update::{complete_navigation, fire_thumbnailer};
use crate::app::{FOOTER_HEIGHT, Message as AppMessage, Shared, TOOLBAR_HEIGHT, Window};
use crate::components::filmstrip;
use crate::media::copies::disk::{DiskCopies, size_on_disk};
use crate::media::copies::make::{self, Subject};
use crate::media::copies::sizes::{self, Facts};
use crate::media::copies::{Fit, Kind, Picture, Quality, Saved, play};
use crate::media::pipeline::{Source, cache_key, thumb_key};
use crate::media::store::ImageKey;
use crate::ui::image_surface::{self, Keepalive};
use state::{Frame, Playing, Step, shape, target};
use widget::Visible;

/// As many loads at once as background thumbnails, whose lane they run in.
const SLOTS: usize = 2;

/// How long the pointer rests on a photo before it plays.
const HOVER_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    SizesRead {
        id: u64,
        reading: u64,
        batch: Vec<(usize, Facts)>,
    },
    /// Every size was read, or the reading failed.
    SizesDone {
        id: u64,
        reading: u64,
    },
    Viewed {
        list: List,
        tiles: Vec<Visible>,
        scale: f32,
    },
    /// A turn in the thumbnail lane.
    Slot {
        id: u64,
        slot: Arc<OwnedSemaphorePermit>,
    },
    Made {
        id: u64,
        index: usize,
        path: PathBuf,
        /// `None` when there was no preview.
        result: Result<Option<Picture>, ()>,
        /// Marks the image as being loaded until this message is handled, so no
        /// turn goes to it again before the result is in. `None` if the job
        /// panicked.
        making: Option<Arc<()>>,
    },
    Fitted {
        id: u64,
        index: usize,
        path: PathBuf,
        fit: Fit,
        texture: Option<Keepalive>,
    },
    Open {
        list: List,
        index: usize,
    },
    OpenInNewWindow {
        list: List,
        index: usize,
    },
    /// Open the menu on a photo.
    Menu {
        list: List,
        index: usize,
    },
    /// The pointer has rested on a photo for a while, or no longer does.
    Rested {
        list: List,
        index: Option<usize>,
    },
    Played {
        id: u64,
        hover: u64,
        frame: Frame,
    },
    /// The gallery may have been out of sight for long enough to free its images.
    Evict {
        id: u64,
        since: Hidden,
    },
    /// Files changed, and nothing saved of their old version is left. For every
    /// window's gallery.
    Changed(Change),
}

/// Since when a gallery is out of sight, as the counter that tells whether it
/// came back.
#[derive(Debug, Clone, Copy)]
pub enum Hidden {
    Closed(u64),
    /// Its window went to the background.
    Background(u64),
}

#[derive(Debug, Clone)]
pub struct Change {
    paths: Arc<HashSet<PathBuf>>,
    /// Other files may have changed too.
    lost: bool,
    /// Keeps the files from being loaded until the message is handled.
    held: Arc<()>,
}

impl Message {
    /// Whether this is the app talking to itself, not the user doing something.
    pub fn is_passive(&self) -> bool {
        !matches!(
            self,
            Message::Toggle
                | Message::Open { .. }
                | Message::OpenInNewWindow { .. }
                | Message::Menu { .. }
        )
    }

    /// Whether this can leave another window's gallery with something to do.
    pub fn is_shared(&self) -> bool {
        matches!(self, Message::Made { .. })
    }
}

/// Whether the settings allow a gallery.
pub fn is_enabled(shared: &Shared) -> bool {
    shared.config.advanced.gallery.enabled
}

pub(crate) fn update(win: &mut Window, shared: &mut Shared, message: Message) -> Task<AppMessage> {
    match message {
        Message::Toggle if win.gallery_open() => close(win, shared),
        Message::Toggle => open(win, shared),
        Message::SizesRead { id, reading, batch } => {
            let area = area(win, shared);
            let Some(gallery) = named(win, id).filter(|g| g.readings == reading) else {
                return Task::none();
            };
            for (index, facts) in &batch {
                let path = &gallery.files[*index];
                if let Some(size) = facts.size.filter(|_| !gallery.writing.contains(path)) {
                    // An old picture would be stretched.
                    let key = thumb_key(&Source::Fs, path);
                    let copies = &mut shared.gallery.copies;
                    copies.drop_outdated(&key, |old| old.original != size);
                }
            }
            gallery.learn(batch);
            let shape = shape(&shared.config.advanced.gallery);
            gallery.shown = gallery.shown || gallery.can_show(shape, area);
            pump(win, shared)
        }
        Message::SizesDone { id, reading } => {
            if let Some(gallery) = named(win, id).filter(|g| g.readings == reading) {
                gallery.reading = None;
                gallery.shown = true;
            }
            pump(win, shared)
        }
        Message::Viewed { list, tiles, scale } => {
            let Some(gallery) = showing(win, list) else {
                return Task::none();
            };
            let in_view: HashSet<_> = tiles.iter().map(|t| &gallery.files[t.index]).collect();
            // One that comes back into view may have lost its picture.
            gallery.previewed.retain(|path| in_view.contains(path));
            gallery.sharpened.retain(|path, _| in_view.contains(path));
            gallery.visible = tiles;
            gallery.scale = scale;
            refresh(win, shared)
        }
        Message::Slot { id, slot } => {
            let started = start_job(win, shared, id, slot);
            Task::batch([started, pump(win, shared)])
        }
        Message::Made {
            id,
            index,
            path,
            result,
            making,
        } => {
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            let source = &viewer.source;
            let Some(gallery) = viewer.gallery.as_mut().filter(|g| g.id == id) else {
                return Task::none();
            };
            gallery.jobs = gallery.jobs.saturating_sub(1);
            let key = thumb_key(source, &path);
            if making.is_some_and(|making| !shared.gallery.end_making(&key, &making)) {
                // The file changed since.
                return Task::none();
            }
            let index = gallery.place(&path, index);
            match result {
                Ok(Some(picture)) => {
                    if let Some(index) = index {
                        gallery.learn_picture(index, &picture);
                    }
                    shared
                        .gallery
                        .copies
                        .insert(key, picture, &gallery.claimant);
                }
                Ok(None) => {}
                Err(()) => {
                    if !gallery.writing.contains(&path) {
                        shared.gallery.copies.drop_outdated(&key, |_| true);
                    }
                    gallery.fail(path, index);
                }
            }
            // Every window's gallery is refreshed after this.
            start_playing(viewer, shared)
        }
        Message::Fitted {
            id,
            index,
            path,
            fit,
            texture,
        } => {
            let Some(viewer) = win.viewer_mut() else {
                return Task::none();
            };
            let Some(gallery) = viewer.gallery.as_mut().filter(|g| g.id == id) else {
                return Task::none();
            };
            gallery.fitting.remove(&path);
            let Some(texture) = texture.filter(|_| gallery.open) else {
                return Task::none();
            };
            let key = thumb_key(&viewer.source, &path);
            let copies = &mut shared.gallery.copies;
            copies.set_texture(&key, texture, &fit, &gallery.claimant);
            // The tile may have changed size meanwhile.
            match gallery.place(&path, index) {
                Some(index) => fit_tiles(viewer, shared, Some(index)),
                None => Task::none(),
            }
        }
        Message::OpenInNewWindow { list, index } => as_thumbnail(
            win,
            shared,
            list,
            index,
            filmstrip::Message::OpenInNewWindow,
        ),
        Message::Menu { list, index } => {
            as_thumbnail(win, shared, list, index, filmstrip::Message::Menu)
        }
        Message::Open { list, index } if win.modifiers.command() => {
            update(win, shared, Message::OpenInNewWindow { list, index })
        }
        Message::Open { list, index } => {
            if showing(win, list).is_none() {
                return Task::none();
            }
            crate::components::favorites::keep_image(win);
            open_image(win, shared, index)
        }
        Message::Rested { list, index } => {
            let index = index.filter(|_| is_interactive(win));
            let Some(gallery) = showing(win, list) else {
                return Task::none();
            };
            gallery.stop_hover();
            gallery.hovered = index;
            win.viewer_mut()
                .map_or_else(Task::none, |viewer| start_playing(viewer, shared))
        }
        Message::Played { id, hover, frame } => {
            if let Some(gallery) = named(win, id)
                && gallery.hover == hover
                && let Some(playing) = &mut gallery.playing
            {
                playing.frame = Some(frame);
            }
            Task::none()
        }
        Message::Evict { id, since } => {
            let generation = win.decay_generation;
            if let Some(gallery) = named(win, id)
                && match since {
                    Hidden::Closed(changes) => changes == gallery.changes,
                    Hidden::Background(since) => since == generation,
                }
            {
                shared.gallery.copies.release(&gallery.claimant);
            }
            Task::none()
        }
        Message::Changed(change) => {
            for path in change.paths.iter() {
                let key = thumb_key(&Source::Fs, path);
                shared.gallery.end_making(&key, &change.held);
            }
            let Some(viewer) = win.viewer_mut().filter(|viewer| viewer.is_fs()) else {
                return Task::none();
            };
            let Some(gallery) = viewer.gallery.as_mut() else {
                return Task::none();
            };
            gallery.forget(&change.paths, change.lost);
            if !gallery.open {
                return Task::none();
            }
            Task::batch([refresh(win, shared), read_sizes(win, shared)])
        }
    }
}

/// Do with a photo what the filmstrip does with the thumbnail of its file.
fn as_thumbnail(
    win: &mut Window,
    shared: &mut Shared,
    list: List,
    index: usize,
    message: fn(PathBuf) -> filmstrip::Message,
) -> Task<AppMessage> {
    let path = showing(win, list).and_then(|gallery| gallery.files.get(index).cloned());
    path.map_or_else(Task::none, |path| {
        crate::components::favorites::keep_image(win);
        filmstrip::update(win, shared, message(path))
    })
}

/// The window's open gallery, if it still shows `list`.
fn showing(win: &mut Window, list: List) -> Option<&mut Gallery> {
    let viewer = win.viewer_mut()?;
    let revision = viewer.nav.revision();
    let gallery = viewer.gallery.as_deref_mut()?;
    (gallery.open && gallery.list() == list && gallery.revision == revision).then_some(gallery)
}

/// Whether nothing over the photos takes the clicks and keys.
fn is_interactive(win: &Window) -> bool {
    win.open_menu.is_none()
        && win.modal.is_none()
        && win.context_menu_pos.is_none()
        && !win.help_open
        && !win.folder_panel.is_open()
}

/// The window's gallery, open or not, if it is still the one named `id`.
fn named(win: &mut Window, id: u64) -> Option<&mut Gallery> {
    let gallery = win.viewer_mut()?.gallery.as_deref_mut()?;
    (gallery.id == id).then_some(gallery)
}

fn after(delay: Duration, message: Message) -> Task<AppMessage> {
    Task::perform(async move { tokio::time::sleep(delay).await }, move |()| {
        AppMessage::Gallery(message.clone())
    })
}

/// The room a gallery has in the window.
fn area(win: &Window, shared: &Shared) -> Size {
    let chrome = &shared.config.standard.chrome;
    let mut height = win.window_size.height;
    if !win.fullscreen {
        height -= if chrome.toolbar { TOOLBAR_HEIGHT } else { 0.0 };
        height -= if chrome.footer { FOOTER_HEIGHT } else { 0.0 };
    }
    Size::new(win.window_size.width, height.max(1.0))
}

fn open(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    if !is_enabled(shared) {
        return Task::none();
    }
    let area = area(win, shared);
    let scale = image_surface::scale_factor_for(win.id);
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let config = &shared.config.advanced.gallery;
    shared
        .gallery
        .adopt(config, shared.pipeline.disk().is_some());

    let revision = viewer.nav.revision();
    let gallery = viewer.gallery.get_or_insert_with(|| {
        let claimant = shared.gallery.copies.claimant();
        Box::new(Gallery::new(viewer.nav.files().into(), revision, claimant))
    });
    if gallery.revision != revision {
        gallery.follow(viewer.nav.files().into(), revision);
    }
    gallery.open = true;
    gallery.changes += 1;
    gallery.opened_at = Instant::now();
    gallery.open_at = viewer.nav.cursor();
    gallery.scale = scale;
    // What failed or was missing before may be there now.
    gallery.failed.clear();
    gallery.previewed.clear();
    gallery.sharpened.clear();
    gallery.shown = gallery.can_show(shape(config), area);
    win.zoom_slider_open = false;

    let tidying = shared
        .gallery
        .disk()
        .cloned()
        .map_or_else(Task::none, |disk| {
            Task::future(async move {
                let _ = tokio::task::spawn_blocking(move || disk.tidy()).await;
            })
            .discard()
        });
    Task::batch([
        settle(win, shared),
        read_sizes(win, shared),
        pump(win, shared),
        tidying,
    ])
}

/// Go back to the image.
fn close(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(gallery) = viewer.gallery.as_mut() else {
        return Task::none();
    };
    gallery.open = false;
    gallery.shown = false;
    gallery.changes += 1;
    gallery.stop_reading();
    gallery.visible.clear();
    gallery.stop_hover();
    shared.gallery.copies.hide(&gallery.claimant);
    if std::mem::take(&mut gallery.resume_video)
        && let Some(session) = &mut viewer.video.session
    {
        session.play();
    }
    let hidden = Message::Evict {
        id: gallery.id,
        since: Hidden::Closed(gallery.changes),
    };
    let evict = shared.config.advanced.gallery.evict_after_close;
    Task::batch([
        evict.map_or_else(Task::none, |delay| after(delay, hidden)),
        pump(win, shared),
        filmstrip::restore(win, shared),
        crate::app::measure::image_area(win),
    ])
}

/// Close the gallery on the image at `index`.
fn open_image(win: &mut Window, shared: &mut Shared, index: usize) -> Task<AppMessage> {
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    if index == viewer.nav.cursor() {
        viewer.abandon_pending_nav();
        return close(win, shared);
    }
    if let Some(gallery) = viewer.gallery.as_mut() {
        // Another image takes the video's place.
        gallery.resume_video = false;
    }
    let shown = complete_navigation(win, shared, index, true);
    Task::batch([shown, close(win, shared)])
}

/// Escape and closing the window's menus come first, so this is only for a
/// gallery that has nothing over it.
pub(crate) fn escape(win: &mut Window, shared: &mut Shared) -> Option<Task<AppMessage>> {
    (win.gallery_open() && !win.fullscreen).then(|| close(win, shared))
}

/// Bring the gallery in line with the viewer after it handled a message: the
/// folder may have changed, a video may have started behind it, or something may
/// have opened over it.
pub(crate) fn settle(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let interactive = is_interactive(win);
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(gallery) = viewer.gallery.as_mut().filter(|gallery| gallery.open) else {
        return Task::none();
    };
    if let Some(session) = &mut viewer.video.session
        && session.playing
    {
        session.pause();
        gallery.resume_video = true;
    }
    if !interactive && gallery.hovered.is_some() {
        gallery.stop_hover();
    }
    if gallery.revision == viewer.nav.revision() {
        return Task::none();
    }
    gallery.follow(viewer.nav.files().into(), viewer.nav.revision());
    read_sizes(win, shared)
}

/// Read the sizes not known yet, nearest the image being viewed first.
fn read_sizes(win: &mut Window, shared: &Shared) -> Task<AppMessage> {
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(gallery) = viewer.gallery.as_mut() else {
        return Task::none();
    };
    let count = gallery.files.len();
    let order = gallery.unread(crate::nav::outward(gallery.open_at.min(count), 0..count));
    gallery.stop_reading();
    let (id, reading) = (gallery.id, gallery.readings);
    if order.is_empty() {
        gallery.shown = true;
        return Task::none();
    }
    let batches = sizes::read(
        viewer.source.clone(),
        gallery.files.clone(),
        order,
        shared.pipeline.thumb_lane(),
        saved(shared),
    );
    let read = Task::run(batches, move |batch| {
        AppMessage::Gallery(Message::SizesRead { id, reading, batch })
    });
    let done = Task::done(AppMessage::Gallery(Message::SizesDone { id, reading }));
    let (task, handle) = read.chain(done).abortable();
    gallery.reading = Some(handle.abort_on_drop());
    task
}

fn saved(shared: &Shared) -> Saved {
    Saved {
        copies: shared.gallery.disk().cloned(),
        thumbs: shared.pipeline.disk(),
    }
}

/// Claim what is on screen, and make and load whatever it still needs.
pub(crate) fn refresh(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    if !win.minimized
        && let Some(viewer) = win.viewer_mut()
        && viewer.gallery.as_ref().is_some_and(|gallery| gallery.open)
    {
        show(viewer, shared);
        let fits = fit_tiles(viewer, shared, None);
        return Task::batch([fits, pump(win, shared)]);
    }
    pump(win, shared)
}

fn show(viewer: &mut Viewer, shared: &mut Shared) {
    let source = &viewer.source;
    let Some(gallery) = viewer.gallery.as_deref_mut() else {
        return;
    };
    let copies = &mut shared.gallery.copies;
    let in_view = gallery.visible.iter().map(|tile| tile.index);
    let in_view: Vec<_> = in_view
        .map(|index| (index, thumb_key(source, &gallery.files[index])))
        .collect();
    // Before anything is added, which could push one of them out.
    let on_screen = in_view.iter().map(|(_, key)| key.clone()).collect();
    copies.show(on_screen, &gallery.claimant);
    for (index, key) in in_view {
        // The filmstrip's own thumbnail stands in without loading anything.
        if copies.picture(&key).is_none()
            && let Some(thumb) = shared.thumbs.peek(&key)
            && !shared.thumbs.is_outdated(&key)
        {
            copies.insert(key.clone(), stand_in(thumb), &gallery.claimant);
        }
        if let Some(picture) = copies.current(&key) {
            gallery.learn_picture(index, picture);
        } else if gallery.badge(index).is_none() {
            gallery.mark(index, copies.picture(&key).map(|old| old.kind));
        }
    }
}

fn stand_in(thumb: &Thumb) -> Picture {
    Picture {
        handle: thumb.handle.clone(),
        size: thumb.size,
        original: thumb.original_size,
        quality: Quality::Preview,
        kind: Kind::Still,
    }
}

/// Make the textures tiles are missing, at their exact size on screen. `only`
/// limits it to one photo.
fn fit_tiles(viewer: &mut Viewer, shared: &Shared, only: Option<usize>) -> Task<AppMessage> {
    let Some(gallery) = viewer.gallery.as_deref_mut() else {
        return Task::none();
    };
    let id = gallery.id;
    let mut tasks = Vec::new();
    for tile in &gallery.visible {
        let index = tile.index;
        if only.is_some_and(|only| only != index) {
            continue;
        }
        let path = &gallery.files[index];
        if gallery.fitting.contains(path) {
            continue;
        }
        let key = thumb_key(&viewer.source, path);
        let copies = &shared.gallery.copies;
        if let Some(fit) = copies.fit(&key, &gallery.claimant, tile.size) {
            gallery.fitting.insert(path.clone());
            let path = path.clone();
            tasks.push(Task::perform(make_texture(fit.clone()), move |texture| {
                AppMessage::Gallery(Message::Fitted {
                    id,
                    index,
                    path: path.clone(),
                    fit: fit.clone(),
                    texture,
                })
            }));
        }
    }
    Task::batch(tasks)
}

async fn make_texture(fit: Fit) -> Option<Keepalive> {
    let whole = upload(fit.picture).await?;
    if fit.from == fit.to {
        return Some(whole);
    }
    match image_surface::submit_render_downscale(whole.clone(), fit.to) {
        Some(shrunk) => Some(shrunk.await.unwrap_or(whole)),
        None => Some(whole),
    }
}

async fn upload(picture: Handle) -> Option<Keepalive> {
    let (ready, uploaded) = oneshot::channel();
    if !image_surface::submit_upload(picture, ready) {
        return None;
    }
    uploaded.await.ok()
}

/// Ask for turns in the thumbnail lane while there is more to load than turns
/// asked for. The rest of the folder's thumbnails wait until there isn't.
fn pump(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let (strip_width, minimized) = (win.strip_width(), win.minimized);
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let Some(gallery) = viewer.gallery.as_deref_mut() else {
        return Task::none();
    };
    let active = gallery.open && !minimized;
    let work = if active {
        gallery
            .work(&viewer.source, &shared.gallery)
            .take(SLOTS)
            .count()
    } else {
        0
    };
    let id = gallery.id;
    let mut tasks = Vec::new();
    while gallery.slots < work && gallery.slots + gallery.jobs < SLOTS {
        gallery.slots += 1;
        let lane = shared.pipeline.thumb_lane();
        tasks.push(
            Task::future(lane.acquire_owned()).then(move |slot| match slot {
                Ok(slot) => Task::done(AppMessage::Gallery(Message::Slot {
                    id,
                    slot: Arc::new(slot),
                })),
                // The lane closes only with the app.
                Err(_) => Task::none(),
            }),
        );
    }
    let was_loading = gallery.loading;
    gallery.loading = active && (gallery.slots + gallery.jobs > 0 || !gallery.shown);
    if was_loading && !gallery.loading {
        // As many as an open starts, less those still queued.
        let chains = 3usize.saturating_sub(viewer.in_flight_thumbs.len());
        tasks.extend(fire_thumbnailer(
            &shared.pipeline,
            &mut shared.thumbs,
            viewer,
            chains,
            strip_width,
            shared.config.standard.chrome.filmstrip,
        ));
    }
    Task::batch(tasks)
}

/// Load whatever the photos in view need most by now.
fn start_job(
    win: &mut Window,
    shared: &mut Shared,
    id: u64,
    slot: Arc<OwnedSemaphorePermit>,
) -> Task<AppMessage> {
    let minimized = win.minimized;
    let Some(viewer) = win.viewer_mut() else {
        return Task::none();
    };
    let source = &viewer.source;
    let Some(gallery) = viewer.gallery.as_deref_mut().filter(|g| g.id == id) else {
        return Task::none();
    };
    gallery.slots = gallery.slots.saturating_sub(1);
    if !gallery.open || minimized {
        return Task::none();
    }
    let next = gallery.work(source, &shared.gallery).next();
    let Some((tile, step)) = next else {
        return Task::none();
    };
    let index = tile.index;
    let path = gallery.files[index].clone();
    let key = thumb_key(source, &path);
    let held = shared.gallery.copies.current(&key);
    let held = held
        .filter(|picture| picture.quality == Quality::Sharp)
        .map(|picture| (picture.size.1, picture.original.1));
    let target = target(
        &shared.config.advanced.gallery,
        gallery.scale,
        tile.size,
        held,
    );
    match step {
        Step::Preview => {
            gallery.previewed.insert(path.clone());
        }
        Step::Sharp => {
            gallery.sharpened.insert(path.clone(), target.height);
        }
    }
    gallery.jobs += 1;
    let subject = Subject {
        source: source.clone(),
        path: path.clone(),
        loaded: shared.store.settled_ram(&ImageKey::new(source, &path)),
    };
    let making = shared.gallery.start_making(key);
    let opts = shared.pipeline.decode_opts();
    let saved = saved(shared);
    let job = move || {
        let _slot = slot;
        let result = crate::platform::run_below_normal(|| match step {
            Step::Preview => Ok(make::preview(&subject, &saved)),
            Step::Sharp => make::sharp(&subject, target, &opts, saved.copies.as_ref())
                .map(Some)
                .map_err(|_| ()),
        });
        (result, Some(making))
    };
    Task::perform(tokio::task::spawn_blocking(job), move |ended| {
        // Only a job that panicked has nothing to hand over.
        let (result, making) = ended.unwrap_or((Err(()), None));
        AppMessage::Gallery(Message::Made {
            id,
            index,
            path: path.clone(),
            result,
            making,
        })
    })
}

/// Play the photo the pointer rests on, if it can.
fn start_playing(viewer: &mut Viewer, shared: &Shared) -> Task<AppMessage> {
    let source = &viewer.source;
    let Some(gallery) = viewer.gallery.as_deref_mut() else {
        return Task::none();
    };
    let Some(index) = gallery.hovered else {
        return Task::none();
    };
    if gallery.playing.is_some() {
        return Task::none();
    }
    let path = gallery.files[index].clone();
    let key = thumb_key(source, &path);
    let kind = shared.gallery.copies.current(&key).map(|copy| copy.kind);
    let (id, hover) = (gallery.id, gallery.hover);
    let played = move |frame| AppMessage::Gallery(Message::Played { id, hover, frame });
    let task = if crate::video::is_video(&path) {
        // One inside an archive would have to be extracted first.
        if !matches!(source, Source::Fs) {
            return Task::none();
        }
        #[cfg(feature = "video")]
        {
            let hardware = shared.config.standard.video.hardware_decode;
            Task::run(video_frames(path, hardware), played)
        }
        #[cfg(not(feature = "video"))]
        return Task::none();
    } else if kind == Some(Kind::Animation) {
        Task::run(animation_frames(source.clone(), path), played)
    } else {
        return Task::none();
    };
    let (task, handle) = task.abortable();
    gallery.playing = Some(Playing {
        index,
        frame: None,
        _stream: handle.abort_on_drop(),
    });
    task
}

#[cfg(feature = "video")]
fn video_frames(path: PathBuf, hardware: bool) -> impl Stream<Item = Frame> + Send {
    stream::once(async move { crate::video::play_silently(path, hardware) })
        .flat_map(|(id, frames)| frames.map(move |frame| Frame::Video(id, frame)))
}

/// Each frame on the GPU, all of them in one texture.
fn animation_frames(source: Source, path: PathBuf) -> impl Stream<Item = Frame> + Send {
    let frames = stream::once(async move { play::frames(source, path) }).flatten();
    stream::unfold(
        (Box::pin(frames), None::<Keepalive>),
        async |(mut frames, texture)| {
            let frame = frames.next().await?;
            let texture = match texture {
                Some(texture) => {
                    let (ready, written) = oneshot::channel();
                    if !image_surface::submit_write_frame(frame, texture, ready) {
                        return None;
                    }
                    written.await.ok()?
                }
                None => upload(frame).await?,
            };
            Some((Frame::Image(texture.clone()), (frames, Some(texture))))
        },
    )
}

/// The window went to the background or came back. Free a hidden gallery's
/// textures at once, and more after the configured delays.
pub(crate) fn on_state_change(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let generation = win.decay_generation;
    let (focused, minimized) = (win.focused, win.minimized);
    let Some(gallery) = win.viewer_mut().and_then(|viewer| viewer.gallery.as_mut()) else {
        return Task::none();
    };
    let hidden = Message::Evict {
        id: gallery.id,
        since: Hidden::Background(generation),
    };
    let config = &shared.config.advanced.gallery;
    let delay = if minimized {
        gallery.stop_hover();
        shared.gallery.copies.hide(&gallery.claimant);
        config.evict_minimized
    } else if !focused {
        config.evict_unfocused
    } else {
        None
    };
    let evict = delay.map_or_else(Task::none, |delay| after(delay, hidden));
    Task::batch([refresh(win, shared), evict])
}

/// The gallery's copy of an image as a stand-in while the image itself loads.
pub(crate) fn copy_of(shared: &Shared, key: &Path) -> Option<Thumb> {
    let copy = shared.gallery.copies.current(key)?;
    (copy.quality == Quality::Sharp).then(|| Thumb {
        handle: copy.handle.clone(),
        size: copy.size,
        original_size: copy.original,
    })
}

/// The file is being written, so its copy is of the old version.
pub(crate) fn mark_outdated(viewer: &mut Viewer, shared: &mut Shared, path: &Path) {
    let key = thumb_key(&viewer.source, path);
    shared.gallery.copies.mark_outdated(&key);
    if let Some(gallery) = &mut viewer.gallery {
        gallery.writing.insert(path.to_path_buf());
    }
}

/// The files of this viewer's gallery that have a copy in memory.
pub(crate) fn held<'a>(
    viewer: &'a Viewer,
    shared: &'a Shared,
) -> impl Iterator<Item = PathBuf> + 'a {
    let files = viewer
        .gallery
        .iter()
        .flat_map(|gallery| gallery.files.iter());
    files
        .filter(|path| {
            let key = thumb_key(&viewer.source, path);
            shared.gallery.copies.picture(&key).is_some()
        })
        .cloned()
}

/// Delete what is saved of the old version of `paths`, then have every gallery
/// load the new one. They show the old one until then. `lost` says that others may
/// have changed too.
pub(crate) fn files_changed(
    shared: &mut Shared,
    paths: &HashSet<PathBuf>,
    lost: bool,
) -> Task<AppMessage> {
    let keys = paths.iter().map(|path| thumb_key(&Source::Fs, path));
    let change = Change {
        held: shared.gallery.hold_back(keys),
        paths: Arc::new(paths.clone()),
        lost,
    };
    let changed = Task::done(AppMessage::Gallery(Message::Changed(change)));
    delete_saved(shared, paths.iter().cloned().collect()).chain(changed)
}

/// The dimensions the open gallery has read from a file.
pub(crate) fn dimensions(win: &Window, path: &Path) -> Option<(u32, u32)> {
    let gallery = win.viewer()?.gallery.as_deref()?;
    gallery.dimensions(path).filter(|_| gallery.open)
}

/// Keep what is in memory of a file under its new name. What is saved goes by the
/// old one, so that is deleted.
pub(crate) fn renamed(
    win: &mut Window,
    shared: &mut Shared,
    old: &Path,
    new: &Path,
) -> Task<AppMessage> {
    shared.gallery.copies.rename(old, new.to_path_buf());
    if let Some(gallery) = win.viewer_mut().and_then(|viewer| viewer.gallery.as_mut()) {
        gallery.rename(old, new);
    }
    delete_saved(shared, vec![old.to_path_buf()])
}

/// Forget a file that was deleted, in memory and on disk.
pub(crate) fn purge(shared: &mut Shared, path: PathBuf) -> Task<AppMessage> {
    shared.gallery.copies.remove(&path);
    delete_saved(shared, vec![path])
}

fn delete_saved(shared: &Shared, paths: Vec<PathBuf>) -> Task<AppMessage> {
    if shared.pipeline.disk().is_none() {
        return Task::none();
    }
    let delete = move || {
        let Some(disk) = DiskCopies::new(0) else {
            return;
        };
        for path in paths {
            let (container, name) = cache_key(&Source::Fs, &path);
            disk.remove(&container, &name);
        }
    };
    Task::future(async move {
        let _ = tokio::task::spawn_blocking(delete).await;
    })
    .discard()
}

/// Delete the saved copies of files no longer in a folder. Blocking.
pub(crate) fn reconcile<'a>(container: &Path, live: impl IntoIterator<Item = &'a std::ffi::OsStr>) {
    if let Some(disk) = DiskCopies::new(0) {
        disk.reconcile(container, live);
    }
}

/// Delete every saved copy. Blocking.
#[cfg(feature = "disk-thumbs")]
pub(crate) fn clear_saved() {
    if let Some(disk) = DiskCopies::new(0) {
        disk.clear();
    }
}

/// What the saved copies take on disk. Blocking.
pub(crate) fn saved_bytes() -> u64 {
    size_on_disk()
}

/// Free what belonged to galleries that are gone.
pub(crate) fn collect(shared: &mut Shared) {
    shared.gallery.copies.collect();
}

/// Take on changed settings.
pub(crate) fn on_config_change(win: &mut Window, shared: &mut Shared) -> Task<AppMessage> {
    let saves = shared.pipeline.disk().is_some();
    shared.gallery.adopt(&shared.config.advanced.gallery, saves);
    if win.viewer().is_none_or(|viewer| viewer.gallery.is_none()) {
        return Task::none();
    }
    if !is_enabled(shared) {
        let closed = if win.gallery_open() {
            close(win, shared)
        } else {
            Task::none()
        };
        if let Some(viewer) = win.viewer_mut() {
            viewer.gallery = None;
        }
        return closed;
    }
    refresh(win, shared)
}

#[cfg(test)]
mod tests;
