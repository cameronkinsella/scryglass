//! Video playback via FFmpeg's libraries (cargo feature `video`).
//!
//! One session thread demuxes the file in-process. Video packets decode on
//! the GPU when the platform and codec allow, otherwise on multithreaded
//! software, into planar YUV that flows through a bounded channel to the GPU
//! converter. Audio decodes and resamples to f32 PCM for a rodio sink on its
//! own thread, whose position is the master clock. Files without audio use a
//! pause-aware wall clock. Seeking opens a fresh session at the target. No
//! external processes are involved.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ffmpeg_next as ffmpeg;

use crate::media::{MediaError, regime};
use crate::ui::geometry::turned_size;

mod audio;
mod decode;
mod frame;
mod hw;
mod open_files;
mod rotation;
mod session;
#[cfg(feature = "gallery")]
mod silent;
pub use frame::{VideoFrame, YuvFormat, YuvMatrix, YuvRange};
#[cfg(all(test, windows))]
pub use open_files::OpenFile;
pub use open_files::close;
pub use session::{
    SuspendedVideo, TempFileGuard, VideoSession, clean_extraction_dir, extraction_dir,
};
#[cfg(feature = "gallery")]
pub use silent::play_silently;

/// Video container extensions offered in the file list.
pub const EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v"];

/// Whether this path looks like a video file.
pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Initialize FFmpeg once, with routine decoder chatter silenced, because
/// libav's default callback prints warnings (e.g. mp3float's "could not
/// update timestamps for skipped samples") straight to the console.
/// Real failures still log at error level.
fn init_ffmpeg() -> Result<(), ffmpeg::Error> {
    ffmpeg::init()?;
    ffmpeg::log::set_level(ffmpeg::log::Level::Error);
    Ok(())
}

/// A decoded first frame in RGBA, turned upright, with the source's native
/// dimensions as displayed.
pub struct FirstFrame {
    pub width: u32,
    pub height: u32,
    pub native_size: (u32, u32),
    #[cfg(feature = "gallery")]
    pub duration: Option<Duration>,
    pub pixels: Vec<u8>,
}

/// How long an open file is, if it says so.
fn duration(input: &ffmpeg::format::context::Input) -> Option<Duration> {
    let micros = u64::try_from(input.duration()).ok();
    micros.filter(|it| *it > 0).map(Duration::from_micros)
}

/// Decode the first video frame of `path` as RGBA. `fit` gets its upright size
/// and returns the one to scale it to, or `None` to keep it. Blocking, run on a
/// worker. Also serves AVIF stills, which are AV1 keyframes in a HEIF container.
///
/// # Errors
///
/// [`MediaError::Cancelled`] if the file is about to be deleted or renamed, and
/// [`MediaError::Unsupported`] if it has no frame to show.
pub fn first_frame(
    path: &Path,
    fit: impl FnOnce((u32, u32)) -> Option<(u32, u32)>,
) -> Result<FirstFrame, MediaError> {
    let open = open_files::OpenFile::thumbnail(path);
    decode_first_frame(path, fit, open.stop().clone()).ok_or_else(|| {
        if open.stop().load(Ordering::Relaxed) {
            MediaError::Cancelled
        } else {
            MediaError::Unsupported
        }
    })
}

/// Open a file and give up on it once `stop` is set. FFmpeg asks before every
/// read, so a file that never decodes doesn't have to be read to its end.
fn open_until(path: &Path, stop: Arc<AtomicBool>) -> Option<ffmpeg::format::context::Input> {
    init_ffmpeg().ok()?;
    ffmpeg::format::input_with_interrupt(path, move || stop.load(Ordering::Relaxed)).ok()
}

fn decode_first_frame(
    path: &Path,
    fit: impl FnOnce((u32, u32)) -> Option<(u32, u32)>,
    stop: Arc<AtomicBool>,
) -> Option<FirstFrame> {
    let mut input = open_until(path, stop)?;
    let stream = input.streams().best(ffmpeg::media::Type::Video)?;
    let index = stream.index();
    let turns = rotation::stream_rotation(&stream);
    #[cfg(feature = "gallery")]
    let duration = duration(&input);
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        .ok()?
        .decoder()
        .video()
        .ok()?;

    let mut frame = ffmpeg::frame::Video::empty();
    for (packet_stream, packet) in input.packets() {
        if packet_stream.index() != index {
            continue;
        }
        if decoder.send_packet(&packet).is_err() {
            continue;
        }
        if decoder.receive_frame(&mut frame).is_err() {
            continue;
        }

        let (width, height) = (decoder.width(), decoder.height());
        let native_size = turned_size((width, height), turns);
        let fitted = fit(native_size).unwrap_or(native_size);
        let (out_w, out_h) = turned_size(fitted, turns);

        let mut scaler = ffmpeg::software::scaling::Context::get(
            decoder.format(),
            width,
            height,
            ffmpeg::format::Pixel::RGBA,
            out_w,
            out_h,
            ffmpeg::software::scaling::Flags::BILINEAR,
        )
        .ok()?;
        let mut rgba_frame = ffmpeg::frame::Video::empty();
        scaler.run(&frame, &mut rgba_frame).ok()?;

        let stride = rgba_frame.stride(0);
        let row_bytes = out_w as usize * 4;
        let data = rgba_frame.data(0);
        let mut pixels = Vec::with_capacity(row_bytes * out_h as usize);
        for row in 0..out_h as usize {
            let offset = row * stride;
            pixels.extend_from_slice(&data[offset..offset + row_bytes]);
        }

        let (out_w, out_h, pixels) = crate::media::turn_rgba(out_w, out_h, pixels.into(), turns)?;
        return Some(FirstFrame {
            width: out_w,
            height: out_h,
            native_size,
            #[cfg(feature = "gallery")]
            duration,
            pixels,
        });
    }
    None
}

/// A video's upright size and its duration, read without decoding. Blocking,
/// run on a worker. Gives up when the file is about to be deleted or renamed.
pub fn probe(path: &Path) -> Option<((u32, u32), Option<Duration>)> {
    let open = open_files::OpenFile::thumbnail(path);
    let input = open_until(path, open.stop().clone())?;
    let stream = input.streams().best(ffmpeg::media::Type::Video)?;
    let turns = rotation::stream_rotation(&stream);
    let decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        .ok()?
        .decoder()
        .video()
        .ok()?;
    let size = turned_size((decoder.width(), decoder.height()), turns);
    (size.0 > 0 && size.1 > 0).then_some((size, duration(&input)))
}

/// Decode the first frame, scaled to fit `max_dim`, for the filmstrip.
/// Blocking, run on a worker.
pub fn first_frame_thumb(path: &Path, max_dim: u32) -> Result<crate::media::ThumbData, MediaError> {
    let frame = first_frame(path, |size| regime::fit_within(size, max_dim))?;
    Ok(crate::media::ThumbData {
        width: frame.width,
        height: frame.height,
        pixels: frame.pixels,
        original_size: frame.native_size,
    })
}

/// Audio output sample rate. The resampler converts everything to this.
const AUDIO_RATE: u32 = 48000;

/// A UI-poll gap this long (e.g. a window move/resize loop) counts as a
/// stall, so playback freezes instead of drifting.
const STALL: Duration = Duration::from_millis(200);
