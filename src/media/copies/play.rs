//! Plays an animation with one decoded frame in hand at a time, so hovering a
//! long one costs no more memory than a short one.

use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use gif::DisposalMethod;
use iced::futures::{SinkExt, Stream};
use iced::widget::image::Handle;
use image::AnimationDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::media::MediaError;
use crate::media::animation::{FrameCanvas, MIN_DELAY, RawFrame, validate_canvas};
use crate::media::pipeline::Source;

struct Shown {
    pixels: Handle,
    delay: Duration,
}

/// Whether a file holds more than one frame.
pub fn is_animated(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF8") {
        let mut options = gif::DecodeOptions::new();
        options.skip_frame_decoding(true);
        return options.read_info(Cursor::new(bytes)).is_ok_and(|mut gif| {
            matches!(gif.next_frame_info(), Ok(Some(_)))
                && matches!(gif.next_frame_info(), Ok(Some(_)))
        });
    }
    if bytes.starts_with(b"\x89PNG") {
        return PngDecoder::new(Cursor::new(bytes))
            .and_then(|png| png.is_apng())
            .unwrap_or(false);
    }
    if bytes.starts_with(b"RIFF") {
        return WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|webp| webp.has_animation());
    }
    false
}

/// The frames of an animation at full size, each as it falls due, over and
/// over until the stream is dropped. Ends early if the file can't be decoded.
pub fn frames(source: Source, path: PathBuf) -> impl Stream<Item = Handle> {
    let (sender, mut receiver) = mpsc::channel(1);
    tokio::task::spawn_blocking(move || {
        let Ok((bytes, _)) = source.read(&path) else {
            return;
        };
        crate::platform::run_below_normal(|| {
            while play_once(&bytes, |shown| sender.blocking_send(shown).is_ok()).unwrap_or(false) {}
        });
    });
    iced::stream::channel(1, async move |mut output| {
        let mut due = Instant::now();
        while let Some(Shown { pixels, delay }) = receiver.recv().await {
            tokio::time::sleep_until(due).await;
            // A frame that decoded late moves the rest back instead of
            // letting them rush to catch up.
            due = due.max(Instant::now() - MIN_DELAY) + delay;
            if output.send(pixels).await.is_err() {
                return;
            }
        }
    })
}

/// Decode every frame in order. `show` returns whether to go on, and so does
/// this.
fn play_once(bytes: &[u8], show: impl FnMut(Shown) -> bool) -> Result<bool, MediaError> {
    if bytes.starts_with(b"GIF8") {
        play_gif(bytes, show)
    } else if bytes.starts_with(b"\x89PNG") {
        let png = PngDecoder::new(Cursor::new(bytes)).and_then(|png| png.apng());
        play_whole_frames(png.map_err(undecodable)?, show)
    } else {
        let webp = WebPDecoder::new(Cursor::new(bytes)).map_err(undecodable)?;
        play_whole_frames(webp, show)
    }
}

fn play_gif(bytes: &[u8], mut show: impl FnMut(Shown) -> bool) -> Result<bool, MediaError> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut gif = options.read_info(Cursor::new(bytes)).map_err(undecodable)?;
    let (width, height) = (u32::from(gif.width()), u32::from(gif.height()));
    validate_canvas(width, height)?;
    let mut canvas = FrameCanvas::new(width, height);
    let mut any = false;
    while let Some(frame) = gif.read_next_frame().map_err(undecodable)? {
        let frame = RawFrame::from(frame);
        canvas.composite_frame(&frame);
        let shown = Shown {
            pixels: Handle::from_rgba(width, height, canvas.pixels().to_vec()),
            delay: frame.delay,
        };
        if !show(shown) {
            return Ok(false);
        }
        if frame.dispose != DisposalMethod::Any {
            canvas.apply_disposal(&frame);
        }
        any = true;
    }
    Ok(any)
}

fn play_whole_frames<'a>(
    decoder: impl AnimationDecoder<'a>,
    mut show: impl FnMut(Shown) -> bool,
) -> Result<bool, MediaError> {
    let mut any = false;
    for frame in decoder.into_frames() {
        let frame = frame.map_err(undecodable)?;
        let delay = Duration::from(frame.delay()).max(MIN_DELAY);
        let pixels = frame.into_buffer();
        let (width, height) = pixels.dimensions();
        let shown = Shown {
            pixels: Handle::from_rgba(width, height, pixels.into_raw()),
            delay,
        };
        if !show(shown) {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

fn undecodable(error: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(error.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iced::futures::StreamExt;

    /// A 2x1 GIF whose frame `n` turns pixel `n % 2` to red level `n + 1`.
    pub(crate) fn gif(frames: u8) -> Vec<u8> {
        let palette: Vec<u8> = (0..=frames).flat_map(|red| [red, 0, 0]).collect();
        let mut bytes = Vec::new();
        let mut encoder = gif::Encoder::new(&mut bytes, 2, 1, &palette).unwrap();
        for n in 0..frames {
            let whole = n == 0;
            encoder
                .write_frame(&gif::Frame {
                    left: if whole { 0 } else { u16::from(n % 2) },
                    width: if whole { 2 } else { 1 },
                    height: 1,
                    delay: 2,
                    dispose: DisposalMethod::Keep,
                    buffer: vec![n + 1; if whole { 2 } else { 1 }].into(),
                    ..gif::Frame::default()
                })
                .unwrap();
        }
        drop(encoder);
        bytes
    }

    fn still_png() -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::new(2, 1)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn reds(handle: &Handle) -> Vec<u8> {
        match handle {
            Handle::Rgba { pixels, .. } => pixels.iter().step_by(4).copied().collect(),
            _ => panic!("expected pixels"),
        }
    }

    #[test]
    fn only_files_with_several_frames_are_animated() {
        assert!(is_animated(&gif(2)));
        assert!(!is_animated(&gif(1)));
        assert!(!is_animated(&still_png()));
        assert!(!is_animated(b"GIF8 but not really"));
        assert!(!is_animated(b"RIFF????WEBP"));
        assert!(!is_animated(b""));
    }

    #[test]
    fn each_frame_builds_on_the_last() {
        let mut seen = Vec::new();
        let finished = play_once(&gif(3), |shown| {
            assert_eq!(shown.delay, MIN_DELAY);
            seen.push(reds(&shown.pixels));
            true
        });
        assert!(finished.unwrap());
        assert_eq!(seen, [[1, 1], [1, 2], [3, 2]]);
    }

    #[test]
    fn decoding_stops_when_told_to() {
        let mut seen = 0;
        let finished = play_once(&gif(3), |_| {
            seen += 1;
            false
        });
        assert!(!finished.unwrap());
        assert_eq!(seen, 1);
    }

    #[tokio::test]
    async fn an_animation_loops_until_dropped() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.gif");
        std::fs::write(&path, gif(2)).unwrap();
        let shown: Vec<_> = frames(Source::Fs, path)
            .take(5)
            .map(|handle| reds(&handle))
            .collect()
            .await;
        assert_eq!(shown, [[1, 1], [1, 2], [1, 1], [1, 2], [1, 1]]);
    }

    #[tokio::test]
    async fn an_unreadable_file_plays_nothing() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.gif");
        assert_eq!(frames(Source::Fs, path.clone()).count().await, 0);
        std::fs::write(&path, b"GIF89a").unwrap();
        assert_eq!(frames(Source::Fs, path).count().await, 0);
    }
}
