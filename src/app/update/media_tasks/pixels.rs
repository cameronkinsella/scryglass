//! Full pixels for copying a file that may not be loaded.

use std::path::PathBuf;

use crate::media::animation::first_frame_rgba;
use crate::media::pipeline::{Lane, Pipeline, Source};
use crate::media::{DecodedMedia, MediaError};
use crate::video::TempFileGuard;

pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decode `path` in full, or the first frame of an animation or video. Moving
/// to another image doesn't cancel it.
pub(crate) async fn load_pixels(
    pipeline: Pipeline,
    source: Source,
    path: PathBuf,
) -> Result<Pixels, MediaError> {
    if crate::video::is_video(&path) {
        return tokio::task::spawn_blocking(move || first_video_frame(&source, path))
            .await
            .map_err(|e| MediaError::Decode(e.to_string()))?;
    }
    let scope = pipeline.shared_scope();
    let generation = pipeline.generation_for(scope);
    let opts = pipeline.decode_opts();
    let media = pipeline
        .load_for(scope, source, path, opts, Lane::Current, generation)
        .await?;
    Ok(match media {
        DecodedMedia::Static(image) => Pixels {
            width: image.width,
            height: image.height,
            rgba: image.pixels,
        },
        DecodedMedia::Animated(animation) => Pixels {
            width: animation.width,
            height: animation.height,
            rgba: first_frame_rgba(&animation),
        },
    })
}

/// FFmpeg reads from disk, so an archive entry is unpacked first. Blocking.
fn first_video_frame(source: &Source, path: PathBuf) -> Result<Pixels, MediaError> {
    let (file, _unpacked) = match source {
        Source::Fs => (path, None),
        Source::Archive(index) => {
            let file = crate::app::update::video_flow::extract_entry(index, &path)
                .map_err(MediaError::Read)?;
            (file.clone(), Some(TempFileGuard::new(file)))
        }
    };
    let frame = crate::video::first_frame_thumb(&file, u32::MAX)?;
    Ok(Pixels {
        width: frame.width,
        height: frame.height,
        rgba: frame.pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{archive_source, write_gif, write_png};

    #[tokio::test]
    async fn reads_a_file_and_an_archive_entry_in_full() {
        let dir = tempfile::tempdir().unwrap();
        // Larger than a thumbnail, so a shrunk copy would show.
        let file = write_png(&dir, "big.png", 700, 300);
        let pixels = load_pixels(Pipeline::new(None), Source::Fs, file)
            .await
            .unwrap();
        assert_eq!((pixels.width, pixels.height), (700, 300));
        assert_eq!(pixels.rgba.len(), 700 * 300 * 4);

        let source = archive_source(&dir, &["one.png", "two.png"]);
        let pixels = load_pixels(Pipeline::new(None), source, "two.png".into())
            .await
            .unwrap();
        assert_eq!(pixels.rgba.len() as u32, pixels.width * pixels.height * 4);
    }

    #[tokio::test]
    async fn an_animation_gives_its_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let file = write_gif(&dir, "a.gif", &[[255, 0, 0], [0, 0, 255]]);
        let pixels = load_pixels(Pipeline::new(None), Source::Fs, file)
            .await
            .unwrap();
        assert_eq!(pixels.rgba[..4], [255, 0, 0, 255]);
    }

    #[tokio::test]
    async fn a_missing_file_is_an_error() {
        let load = load_pixels(Pipeline::new(None), Source::Fs, "nowhere.png".into());
        assert!(load.await.is_err());
    }
}
