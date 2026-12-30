//! Plays a video as pictures only, for the gallery.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use iced::futures::{Stream, stream};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::VideoFrame;
use super::decode::spawn_decode_thread;
use super::session::next_session_id;

/// Play `path` over and over without its sound. Yields each frame when it falls
/// due, along with the id its textures go by. Dropping the stream stops the
/// decoding, and a file that can't be played ends it.
pub fn play_silently(
    path: PathBuf,
    hardware: bool,
) -> (u64, impl Stream<Item = Arc<VideoFrame>> + Send) {
    let stop = StopOnDrop(Arc::default());
    let frames = spawn_decode_thread(
        path,
        Duration::ZERO,
        stop.0.clone(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        None,
        hardware,
        Arc::new(AtomicBool::new(true)),
    );
    let (sender, receiver) = mpsc::channel(1);
    tokio::task::spawn_blocking(move || {
        while let Ok(frame) = frames.recv() {
            if sender.blocking_send(frame).is_err() {
                return;
            }
        }
    });
    (next_session_id(), in_time(receiver, stop))
}

/// Tells the decode threads to stop.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Hold each frame back until its timestamp, counted from the first frame.
fn in_time<T: Send>(
    frames: mpsc::Receiver<VideoFrame>,
    alive: T,
) -> impl Stream<Item = Arc<VideoFrame>> + Send {
    stream::unfold(
        (frames, None, alive),
        async move |(mut frames, started, alive)| {
            let frame = frames.recv().await?;
            let started = started.unwrap_or_else(|| Instant::now() - frame.timestamp);
            tokio::time::sleep_until(started + frame.timestamp).await;
            Some((Arc::new(frame), (frames, Some(started), alive)))
        },
    )
}

#[cfg(test)]
mod tests {
    use iced::futures::StreamExt;

    use super::*;
    use crate::video::{YuvFormat, YuvMatrix, YuvRange};

    fn frame(millis: u64) -> VideoFrame {
        VideoFrame {
            id: millis,
            width: 2,
            height: 2,
            chroma_width: 1,
            chroma_height: 1,
            format: YuvFormat::I420,
            y: vec![0; 4],
            u: vec![0],
            v: vec![0],
            matrix: YuvMatrix::Bt709,
            range: YuvRange::Limited,
            rotation: 0,
            timestamp: Duration::from_millis(millis),
        }
    }

    #[tokio::test]
    async fn no_frame_comes_before_it_is_due() {
        let (sender, receiver) = mpsc::channel(8);
        for millis in [40, 50, 90] {
            sender.send(frame(millis)).await.unwrap();
        }
        drop(sender);
        let start = Instant::now();
        let shown: Vec<_> = in_time(receiver, ())
            .map(|frame| (frame.id, start.elapsed()))
            .collect()
            .await;
        assert_eq!(shown.len(), 3);
        for (id, elapsed) in shown {
            assert!(
                elapsed >= Duration::from_millis(id - 40),
                "{id}: {elapsed:?}"
            );
        }
    }

    #[tokio::test]
    async fn dropping_the_stream_stops_the_decoder() {
        let stop = Arc::new(AtomicBool::new(false));
        let (_sender, receiver) = mpsc::channel(1);
        drop(in_time(receiver, StopOnDrop(stop.clone())));
        assert!(stop.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn a_file_that_is_no_video_ends_at_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, b"nope").unwrap();
        let (_, frames) = play_silently(path, false);
        assert_eq!(frames.count().await, 0);
    }
}
