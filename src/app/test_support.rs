//! Headless `App` builders for tests: no GPU, no disk store, an in-memory
//! `Nav`. The update layer holds no GPU state, so these are enough to drive
//! messages through `update` and assert state transitions.

use std::collections::HashMap;
use std::path::PathBuf;

use iced::widget::image::Handle;
use iced::{Size, window};

use crate::anim::AnimPlayer;
use crate::app::state::{Session, Thumb, Viewer};
use crate::config::AppConfig;
use crate::media::pipeline::{Pipeline, Source, thumb_key};
use crate::nav::Nav;

use super::{App, Shared, Window};

/// A headless single-window app for tests, holding the per-window [`Window`]
/// and the [`Shared`] state directly so component tests can drive an update
/// fn with `&mut app.window, &mut app.shared` and assert on either half. Lift
/// it into a real multi-window [`App`] with [`into_app`] for the few tests
/// that exercise the top-level update/view.
pub(crate) struct TestApp {
    pub(crate) window: Window,
    pub(crate) shared: Shared,
}

impl TestApp {
    pub(crate) fn viewer(&self) -> Option<&Viewer> {
        self.window.viewer()
    }

    pub(crate) fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        self.window.viewer_mut()
    }
}

/// A headless app with an empty session and default config.
pub(crate) fn empty_app() -> TestApp {
    TestApp {
        shared: Shared {
            config: AppConfig::default(),
            pipeline: Pipeline::new(None),
            store: crate::media::store::Store::default(),
            anim_store: crate::media::store::Store::default(),
            thumbs: crate::media::cache::ImageCache::new(
                AppConfig::default().advanced.resource.thumbnail_budget(),
            ),
            favorites: Default::default(),
            #[cfg(feature = "gallery")]
            gallery: crate::components::gallery::Store::default(),
            disk_cache_size: None,
            associations_registered: false,
            #[cfg(feature = "update-check")]
            update_status: None,
            copies: Default::default(),
            #[cfg(target_os = "windows")]
            working_set: crate::app::WorkingSet::default(),
        },
        window: Window {
            id: window::Id::unique(),
            session: Session::Empty,
            open_menu: None,
            viewport_size: Size::new(800.0, 600.0),
            chrome_pad: Size::ZERO,
            image_area_origin: iced::Point::ORIGIN,
            last_cursor_pos: iced::Point::ORIGIN,
            tile_epoch: 0,
            window_size: Size::new(800.0, 600.0),
            window_pos: iced::Point::ORIGIN,
            maximized: false,
            restored_size: Size::new(800.0, 600.0),
            restored_pos: iced::Point::ORIGIN,
            context_menu_pos: None,
            context_menu_file: None,
            context_menu_switch_held: false,
            modifiers: iced::keyboard::Modifiers::default(),
            zoom_slider_open: false,
            fullscreen: false,
            focused: true,
            probe_generation: 0,
            decay_generation: 0,
            minimized: false,
            video_resumes_on_restore: false,
            video_waits: false,
            help_open: false,
            folder_panel: Default::default(),
            modal: None,
            opening_since: None,
            #[cfg(windows)]
            explorer_source: None,
            #[cfg(feature = "favorites")]
            favorites_opening: None,
            toasts: Vec::new(),
            next_toast_id: 0,
        },
    }
}

/// A headless app viewing the given file names, cursor on `cursor`.
pub(crate) fn viewing_app(names: &[&str], cursor: usize) -> TestApp {
    let files: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    let start = files[cursor].clone();
    let nav = Nav::new(files, &start).unwrap();
    let viewer = Viewer::new(nav, Source::Fs, AnimPlayer::new());
    let mut app = empty_app();
    app.window.session = Session::Viewing(Box::new(viewer));
    app
}

/// Lift a single-window [`TestApp`] into a real [`App`], returning the id of
/// its one window. For tests that drive the top-level `update`/`view`.
pub(crate) fn into_app(app: TestApp) -> (App, window::Id) {
    let id = app.window.id;
    let mut windows = HashMap::new();
    windows.insert(id, app.window);
    (
        App {
            shared: app.shared,
            windows,
        },
        id,
    )
}

/// A small RGBA thumbnail built from a CPU `Handle` (no GPU upload).
pub(crate) fn thumb(w: u32, h: u32) -> Thumb {
    let handle = Handle::from_rgba(w, h, vec![0u8; (w * h * 4) as usize]);
    Thumb {
        handle,
        size: (w, h),
        original_size: (w, h),
    }
}

/// Give `path` a cached thumbnail, so the viewer treats it as displayable
/// (a blur is on hand) without any GPU upload.
pub(crate) fn cache_thumb(app: &mut TestApp, path: &str, w: u32, h: u32) {
    let source = app
        .window
        .viewer()
        .map(|v| v.source.clone())
        .unwrap_or(Source::Fs);
    let thumb = thumb(w, h);
    let cost = thumb.byte_cost();
    app.shared
        .thumbs
        .insert(thumb_key(&source, std::path::Path::new(path)), thumb, cost);
}

/// Give `path` a resident leased image in the window's cache, backed by the
/// shared store (as if decoded and uploaded to a full-res texture), so the
/// viewer treats it as a resident sharp image with no real decode or GPU work.
pub(crate) fn cache_image(app: &mut TestApp, path: &str) {
    use crate::media::store::{ImageKey, RamImage, Tier};
    let source = app
        .window
        .viewer()
        .map(|v| v.source.clone())
        .unwrap_or(Source::Fs);
    let p = PathBuf::from(path);
    let key = ImageKey::new(&source, &p);
    let (lease, _) = app
        .shared
        .store
        .request(key.clone(), p.clone(), source, Tier::Full);
    app.shared.store.on_decoded(
        key.clone(),
        RamImage {
            handle: Handle::from_rgba(2, 2, vec![0u8; 16]),
            original_size: (2, 2),
            decode_time: None,
        },
    );
    app.shared
        .store
        .on_minted(key, Tier::Full, crate::ui::image_surface::test_keepalive());
    if let Some(viewer) = app.window.viewer_mut() {
        viewer.cache.insert(p, lease);
    }
}

/// Lays out the real view across rebuilds, keeping widget state between them
/// as iced does, to check where the filmstrip is scrolled to.
pub(crate) struct StripUi {
    id: window::Id,
    cache: iced_runtime::user_interface::Cache,
    renderer: iced::Renderer,
}

impl StripUi {
    pub(crate) fn new(id: window::Id) -> Self {
        use iced::advanced::renderer::Headless;
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            iced::Font::DEFAULT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("software renderer");
        Self {
            id,
            cache: Default::default(),
            renderer,
        }
    }

    /// Rebuild the view for the app's current state and run `operation` on it.
    fn operate(&mut self, app: &App, operation: &mut dyn iced::advanced::widget::Operation) {
        let size = app.windows[&self.id].window_size;
        let mut ui = iced_runtime::UserInterface::build(
            super::view(app, self.id),
            size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        ui.operate(&self.renderer, operation);
        self.cache = ui.into_cache();
    }

    /// Run the widget operations a task has ready, without waiting on timers.
    /// Polling starts everything in the task, so never pass one that also
    /// saves the config.
    pub(crate) fn run<T: 'static>(&mut self, app: &App, task: iced::Task<T>) {
        use iced::futures::{FutureExt, StreamExt};
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            return;
        };
        while let Some(Some(action)) = stream.next().now_or_never() {
            if let iced_runtime::Action::Widget(mut operation) = action {
                self.operate(app, operation.as_mut());
            }
        }
    }

    /// Where the strip is scrolled to, or `None` when it is not on screen.
    pub(crate) fn offset(&mut self, app: &App) -> Option<f32> {
        struct Read {
            id: iced::widget::Id,
            offset: Option<f32>,
        }
        impl iced::advanced::widget::Operation for Read {
            fn traverse(
                &mut self,
                operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
            ) {
                operate(self);
            }

            fn scrollable(
                &mut self,
                id: Option<&iced::widget::Id>,
                _bounds: iced::Rectangle,
                _content_bounds: iced::Rectangle,
                translation: iced::Vector,
                _state: &mut dyn iced::advanced::widget::operation::Scrollable,
            ) {
                if id == Some(&self.id) {
                    self.offset = Some(translation.x);
                }
            }
        }
        let mut read = Read {
            id: crate::components::filmstrip::filmstrip_id(self.id),
            offset: None,
        };
        self.operate(app, &mut read);
        read.offset
    }
}

/// An app viewing file 500 of 1000, with its strip scrolled to 5000 px.
pub(crate) fn scrolled_strip() -> (App, window::Id, StripUi) {
    let names: Vec<String> = (0..1000).map(|i| format!("{i:04}.png")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut app, id) = into_app(viewing_app(&refs, 500));
    let mut ui = StripUi::new(id);
    let viewer = app.windows.get_mut(&id).unwrap().viewer_mut().unwrap();
    let scroll = crate::components::filmstrip::scroll_strip(viewer, id, 5000.0);
    ui.run(&app, scroll);
    assert_eq!(ui.offset(&app), Some(5000.0));
    (app, id, ui)
}

/// Open the context menu on the thumbnail of `path`.
pub(crate) fn open_menu_on(app: &mut TestApp, path: &str) {
    use crate::components::context_menu;
    let source = app.viewer().unwrap().source.clone();
    let target = super::target::Target::thumbnail(source, path.into());
    let show = context_menu::Message::ShowFile(target);
    let _ = context_menu::update(&mut app.window, &mut app.shared, show);
}

/// Everything a task produces, waiting for it to finish.
pub(crate) async fn finish<T: 'static>(task: iced::Task<T>) -> Vec<T> {
    use iced::futures::StreamExt;
    let outputs = actions(task, |action| match action {
        iced_runtime::Action::Output(output) => Some(output),
        _ => None,
    });
    outputs.collect().await
}

/// The texts a task puts on the clipboard.
pub(crate) fn clipboard_texts<T: 'static>(
    task: iced::Task<T>,
) -> impl iced::futures::Stream<Item = String> {
    use iced_runtime::{Action, clipboard};
    actions(task, |action| match action {
        Action::Clipboard(clipboard::Action::Write { contents, .. }) => Some(contents),
        _ => None,
    })
}

/// What `pick` takes from the actions a task asks the runtime for.
pub(crate) fn actions<T: 'static, A>(
    task: iced::Task<T>,
    pick: impl Fn(iced_runtime::Action<T>) -> Option<A>,
) -> impl iced::futures::Stream<Item = A> {
    use iced::futures::{StreamExt, stream};
    stream::iter(iced_runtime::task::into_stream(task))
        .flatten()
        .filter_map(move |action| std::future::ready(pick(action)))
}

/// Reads a video as making its thumbnail does, until told to stop. Windows
/// can't rename or delete the file before that.
#[cfg(all(windows, feature = "video"))]
pub(crate) struct ThumbnailRead {
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<bool>,
}

#[cfg(all(windows, feature = "video"))]
impl ThumbnailRead {
    pub(crate) fn start(path: &std::path::Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::atomic::Ordering::Relaxed;

        let open = crate::video::OpenFile::thumbnail(path);
        // FFmpeg shares reading and writing, but not deleting.
        let mut options = std::fs::OpenOptions::new();
        let file = options.read(true).share_mode(0x1 | 0x2).open(path);
        let finished = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
        let ended = finished.clone();
        let thread = std::thread::spawn(move || {
            while !open.stop().load(Relaxed) && !ended.load(Relaxed) {
                std::thread::yield_now();
            }
            drop(file);
            open.stop().load(Relaxed)
        });
        Self { finished, thread }
    }

    /// Whether anything told it to stop.
    pub(crate) fn was_stopped(self) -> bool {
        self.finished
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.thread.join().unwrap()
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba([200, 100, 50, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

pub(crate) fn write_png(dir: &tempfile::TempDir, name: &str, width: u32, height: u32) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, png(width, height)).unwrap();
    path
}

/// A 2 by 2 GIF with one frame per color.
pub(crate) fn write_gif(dir: &tempfile::TempDir, name: &str, colors: &[[u8; 3]]) -> PathBuf {
    let path = dir.path().join(name);
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = gif::Encoder::new(file, 2, 2, &[]).unwrap();
    for color in colors {
        let frame = gif::Frame::from_rgb(2, 2, &color.repeat(4));
        encoder.write_frame(&frame).unwrap();
    }
    path
}

/// The opened `photos.zip` in `dir`, holding these images.
pub(crate) fn archive_source(dir: &tempfile::TempDir, entries: &[&str]) -> Source {
    let image = png(4, 4);
    let entries: Vec<_> = entries.iter().map(|entry| (*entry, &image[..])).collect();
    archive_of(&dir.path().join("photos.zip"), &entries)
}

/// The folder went quiet after `files` changed, or with events that got `lost`.
#[cfg(feature = "gallery")]
pub(crate) fn settled(files: &[&str], lost: bool) -> crate::app::MediaMessage {
    let files = files.iter().map(std::path::PathBuf::from).collect();
    let changes = crate::app::folder_watch::Changes { files, lost };
    crate::app::MediaMessage::FilesSettled(changes)
}

/// `files` were just written to.
#[cfg(feature = "gallery")]
pub(crate) fn changed(files: &[&str]) -> crate::app::MediaMessage {
    crate::app::MediaMessage::FilesChanged(crate::app::folder_watch::Changes {
        files: files.iter().map(std::path::PathBuf::from).collect(),
        lost: false,
    })
}

/// A new zip at `path`, opened.
pub(crate) fn archive_of(path: &std::path::Path, entries: &[(&str, &[u8])]) -> Source {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (entry, bytes) in entries {
        zip.start_file(*entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    let index = crate::media::archive::ArchiveIndex::open(path).unwrap();
    Source::Archive(std::sync::Arc::new(index))
}

/// Draw `element` as the frame at `now`. Returns when it wants the next one, and
/// its pixels.
pub fn draw_at<Message>(
    element: iced::Element<'_, Message>,
    now: iced::time::Instant,
) -> (iced::window::RedrawRequest, Vec<u8>) {
    use iced::advanced::renderer::{Headless, Style};
    use iced::{Color, Event, Font, Renderer, Size, Theme, mouse, window};
    use iced_runtime::user_interface::{Cache, State, UserInterface};

    let renderer = <Renderer as Headless>::new(Font::DEFAULT, 16.0.into(), Some("tiny-skia"));
    let mut renderer = iced::futures::executor::block_on(renderer).unwrap();
    let size = Size::new(400, 200);
    let bounds = Size::new(400.0, 200.0);
    let mut ui = UserInterface::build(element, bounds, Cache::new(), &mut renderer);
    let (state, _) = ui.update(
        &[Event::Window(window::Event::RedrawRequested(now))],
        mouse::Cursor::Unavailable,
        &mut renderer,
        &mut iced::advanced::clipboard::Null,
        &mut Vec::new(),
    );
    let State::Updated { redraw_request, .. } = state else {
        panic!("the interface is outdated");
    };
    let style = Style {
        text_color: Color::WHITE,
    };
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &style,
        mouse::Cursor::Unavailable,
    );
    (redraw_request, renderer.screenshot(size, 1.0, Color::BLACK))
}

/// Where the text of a tooltip is with the pointer at this point of a window of
/// this `size`, or `None` if nothing there has a tooltip.
#[cfg(any(feature = "favorites", feature = "folder-panel", feature = "gallery"))]
pub fn tip_at<Message>(
    mut element: iced::Element<'_, Message>,
    size: Size,
    pointer: iced::Point,
) -> Option<iced::Rectangle> {
    use iced::advanced::renderer::Headless;
    use iced::advanced::{Layout, Shell, clipboard, layout, widget::Tree};
    use iced::{Event, Font, Rectangle, Renderer, Vector, mouse, time::Instant};

    let renderer = <Renderer as Headless>::new(Font::DEFAULT, 16.0.into(), Some("tiny-skia"));
    let renderer = iced::futures::executor::block_on(renderer).unwrap();
    let viewport = Rectangle::with_size(size);
    let mut tree = Tree::new(&element);
    let widget = element.as_widget_mut();
    let node = widget.layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
    widget.update(
        &mut tree,
        &Event::Window(window::Event::RedrawRequested(Instant::now())),
        Layout::new(&node),
        mouse::Cursor::Available(pointer),
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut Vec::new()),
        &viewport,
    );
    let layout = Layout::new(&node);
    let mut overlay = widget.overlay(&mut tree, layout, &renderer, &viewport, Vector::ZERO)?;
    let node = overlay.as_overlay_mut().layout(&renderer, size);
    let mut layout = Layout::new(&node);
    while let Some(inner) = layout.children().next() {
        layout = inner;
    }
    Some(layout.bounds())
}
