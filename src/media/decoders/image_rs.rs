//! Decoder for the formats handled by the `image` crate:
//! PNG, JPEG, BMP, WebP, TIFF, and ICO.
//!
//! EXIF orientation is read from the decoder and applied to the pixels, so
//! portrait photos display upright. Images larger than the GPU texture cap
//! are downscaled (the original dimensions are preserved for zoom math).

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};

use super::finish;
use crate::media::animation;
#[cfg(feature = "gallery")]
use crate::media::registry::DecodeIntent;
use crate::media::registry::{DecodeOpts, ImageFormat, ReadSeek};
use crate::media::{DecodedMedia, MediaError};

pub struct ImageRs;

impl ImageFormat for ImageRs {
    fn extensions(&self) -> &'static [&'static str] {
        // "gif" decodes as a static first frame. Filesystem GIFs are
        // routed to the animating GifPlayer before reaching the registry,
        // so this only serves GIFs inside archives.
        &[
            "png", "jpg", "jpeg", "bmp", "webp", "tiff", "tif", "ico", "gif",
        ]
    }

    fn sniff(&self, magic: &[u8]) -> bool {
        sniff(magic)
    }

    fn decode(&self, bytes: &[u8], opts: &DecodeOpts) -> Result<DecodedMedia, MediaError> {
        // Animated containers route to the frame decoder. Everything else
        // (and single-frame APNG/WebP) takes the static path below, which
        // yields an animation's first frame.
        #[cfg(feature = "gallery")]
        let first_frame = matches!(opts.intent, DecodeIntent::Gallery { .. });
        #[cfg(not(feature = "gallery"))]
        let first_frame = false;
        if !first_frame && let Some(anim) = decode_animated(bytes)? {
            return Ok(DecodedMedia::Animated(std::sync::Arc::new(anim)));
        }

        let reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| MediaError::Read(e.to_string()))?;
        let mut decoder = reader
            .into_decoder()
            .map_err(|e| MediaError::Decode(e.to_string()))?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut img =
            DynamicImage::from_decoder(decoder).map_err(|e| MediaError::Decode(e.to_string()))?;
        img.apply_orientation(orientation);
        Ok(DecodedMedia::Static(finish(img, opts)))
    }

    fn dimensions(&self, reader: &mut dyn ReadSeek) -> Option<(u32, u32)> {
        let mut start = [0; 2];
        reader.read_exact(&mut start).ok()?;
        reader.rewind().ok()?;
        if start == [0xFF, 0xD8] {
            return jpeg_dimensions(reader);
        }
        let decoder = ImageReader::new(std::io::BufReader::new(reader))
            .with_guessed_format()
            .ok()?
            .into_decoder()
            .ok()?;
        upright(decoder)
    }
}

/// The JPEG decoder reads its whole input before the header, so hand it a
/// growing prefix instead of the file.
fn jpeg_dimensions(reader: &mut dyn ReadSeek) -> Option<(u32, u32)> {
    use std::io::Read;

    /// The longest a JPEG segment can be, so one with a full EXIF block still
    /// tends to need a single read.
    const FIRST_READ: u64 = 1 << 16;

    let mut prefix = Vec::new();
    loop {
        let more = FIRST_READ.max(prefix.len() as u64);
        let read = reader.take(more).read_to_end(&mut prefix).ok()?;
        match image::codecs::jpeg::JpegDecoder::new(Cursor::new(&prefix)) {
            Ok(decoder) => return upright(decoder),
            Err(_) if read as u64 == more => {}
            Err(_) => return None,
        }
    }
}

/// The size a decoder's image has once its EXIF orientation is applied.
fn upright(mut decoder: impl ImageDecoder) -> Option<(u32, u32)> {
    let (width, height) = decoder.dimensions();
    let sideways = matches!(
        decoder.orientation(),
        Ok(Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH)
    );
    Some(if sideways {
        (height, width)
    } else {
        (width, height)
    })
}

/// Decode GIF / APNG / animated WebP frames. Returns `Ok(None)` when the
/// bytes are a different (or single-frame) format.
fn decode_animated(bytes: &[u8]) -> Result<Option<animation::AnimatedImage>, MediaError> {
    if bytes.starts_with(b"GIF8") {
        return animation::decode_gif_bytes(bytes).map(Some);
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .map_err(|e| MediaError::Decode(e.to_string()))?;
        if decoder
            .is_apng()
            .map_err(|e| MediaError::Decode(e.to_string()))?
        {
            return animation::from_image_frames(
                decoder
                    .apng()
                    .map_err(|e| MediaError::Decode(e.to_string()))?,
            )
            .map(Some);
        }
        return Ok(None);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
            .map_err(|e| MediaError::Decode(e.to_string()))?;
        if decoder.has_animation() {
            return animation::from_image_frames(decoder).map(Some);
        }
        return Ok(None);
    }
    Ok(None)
}

/// Recognize the magic bytes of the formats this decoder handles.
fn sniff(magic: &[u8]) -> bool {
    if magic.len() < 12 {
        return false;
    }
    let png = magic.starts_with(&[0x89, b'P', b'N', b'G']);
    let jpeg = magic.starts_with(&[0xFF, 0xD8, 0xFF]);
    let gif = magic.starts_with(b"GIF8");
    let bmp = magic.starts_with(b"BM");
    let webp = magic.starts_with(b"RIFF") && &magic[8..12] == b"WEBP";
    let tiff = magic.starts_with(&[0x49, 0x49, 0x2A, 0x00])
        || magic.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]);
    let ico = magic.starts_with(&[0x00, 0x00, 0x01, 0x00]);
    png || jpeg || gif || bmp || webp || tiff || ico
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::DecodedImage;
    use crate::media::registry::DecodeIntent;

    fn decode(bytes: &[u8], opts: &DecodeOpts) -> DecodedImage {
        match ImageRs.decode(bytes, opts).unwrap() {
            DecodedMedia::Static(img) => img,
            DecodedMedia::Animated(_) => panic!("expected static media"),
        }
    }

    fn encode_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 128, 255, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A JPEG with an EXIF APP1 segment declaring the given orientation,
    /// built by splicing a handcrafted TIFF blob after the SOI marker.
    fn jpeg_with_orientation(width: u32, height: u32, orientation: u16) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(width, height, image::Rgb([10, 20, 30]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        let jpeg = out.into_inner();

        // EXIF payload: "Exif\0\0" + little-endian TIFF header + IFD0 with a
        // single Orientation (0x0112) SHORT entry.
        let mut exif: Vec<u8> = Vec::new();
        exif.extend_from_slice(b"Exif\0\0");
        exif.extend_from_slice(&[0x49, 0x49, 0x2A, 0x00]); // II, magic 42
        exif.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
        exif.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
        exif.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
        exif.extend_from_slice(&3u16.to_le_bytes()); // type SHORT
        exif.extend_from_slice(&1u32.to_le_bytes()); // count
        exif.extend_from_slice(&orientation.to_le_bytes());
        exif.extend_from_slice(&0u16.to_le_bytes()); // value padding
        exif.extend_from_slice(&0u32.to_le_bytes()); // no next IFD

        let mut app1: Vec<u8> = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        app1.extend_from_slice(&exif);

        // Splice APP1 right after SOI (first two bytes).
        let mut spliced = jpeg[..2].to_vec();
        spliced.extend_from_slice(&app1);
        spliced.extend_from_slice(&jpeg[2..]);
        spliced
    }

    #[test]
    fn decodes_png_with_correct_dimensions() {
        let img = decode(&encode_png(4, 2), &DecodeOpts::default());
        assert_eq!((img.width, img.height), (4, 2));
        assert_eq!(img.original_size, (4, 2));
        assert_eq!(img.pixels.len(), 4 * 2 * 4);
        assert_eq!(&img.pixels[..4], &[0, 128, 255, 255]);
    }

    #[test]
    fn applies_exif_orientation_rotate_90() {
        // Orientation 6 = rotate 90° CW: a 4×2 file displays as 2×4.
        let img = decode(&jpeg_with_orientation(4, 2, 6), &DecodeOpts::default());
        assert_eq!((img.width, img.height), (2, 4));
        assert_eq!(img.original_size, (2, 4));
    }

    #[test]
    fn no_orientation_leaves_dimensions_alone() {
        let img = decode(&jpeg_with_orientation(4, 2, 1), &DecodeOpts::default());
        assert_eq!((img.width, img.height), (4, 2));
    }

    #[test]
    fn oversized_image_downscales_to_cap() {
        // A consumer that cannot tile (the thumbnailer) takes the plain cap.
        let opts = DecodeOpts {
            max_dimension: 64,
            intent: DecodeIntent::Thumbnail,
            ..DecodeOpts::default()
        };
        let img = decode(&encode_png(100, 50), &opts);
        assert_eq!((img.width, img.height), (64, 32));
        assert_eq!(img.original_size, (100, 50));

        // The display path keeps a within-budget oversize whole: the tile
        // pyramid shows it.
        let opts = DecodeOpts {
            max_dimension: 64,
            ..DecodeOpts::default()
        };
        let img = decode(&encode_png(100, 50), &opts);
        assert_eq!((img.width, img.height), (100, 50));
    }

    #[test]
    fn over_budget_image_downscales_to_fit_ram() {
        // Past the texture limit with 20000 decoded bytes, a 5000-byte budget
        // quarters the pixels: each side halves.
        let opts = DecodeOpts {
            max_dimension: 64,
            ram_budget: 5000,
            ..DecodeOpts::default()
        };
        let img = decode(&encode_png(100, 50), &opts);
        assert_eq!((img.width, img.height), (50, 25));
        assert_eq!(img.original_size, (100, 50));
        assert!(img.pixels.len() as u64 <= 5000);
    }

    #[test]
    fn dimensions_match_a_full_decode() {
        let mut long = jpeg_with_orientation(40, 20, 8);
        // A comment segment past the first read, before the frame header.
        for _ in 0..3 {
            let mut comment = vec![0xFF, 0xFE, 0xFF, 0xFF];
            comment.resize(0xFFFF + 2, b' ');
            long.splice(2..2, comment);
        }
        for bytes in [
            encode_png(7, 3),
            jpeg_with_orientation(40, 20, 1),
            jpeg_with_orientation(40, 20, 6),
            long,
        ] {
            let decoded = decode(&bytes, &DecodeOpts::default()).original_size;
            assert_eq!(ImageRs.dimensions(&mut Cursor::new(&bytes)), Some(decoded));
        }
        let mut cut = encode_png(7, 3);
        cut.truncate(12);
        assert_eq!(ImageRs.dimensions(&mut Cursor::new(cut)), None);
        let garbage = Cursor::new([0xFF, 0xD8, 1, 2, 3]);
        assert_eq!(ImageRs.dimensions(&mut { garbage }), None);
    }

    #[cfg(feature = "gallery")]
    #[test]
    fn the_gallery_decodes_to_its_height() {
        let opts = DecodeOpts {
            intent: DecodeIntent::Gallery { height: 30 },
            ..DecodeOpts::default()
        };
        let img = decode(&encode_png(200, 100), &opts);
        assert_eq!((img.width, img.height), (60, 30));
        assert_eq!(img.original_size, (200, 100));
        let img = decode(&encode_png(20, 10), &opts);
        assert_eq!((img.width, img.height), (20, 10));
    }

    #[test]
    fn sniffs_common_formats() {
        assert!(sniff(&encode_png(1, 1)[..16]));
        let jpeg = jpeg_with_orientation(1, 1, 1);
        assert!(sniff(&jpeg[..16]));
        assert!(!sniff(&[0u8; 16]));
        assert!(!sniff(b"short"));
    }

    #[test]
    fn corrupt_data_is_a_decode_error() {
        let mut bytes = encode_png(4, 4);
        bytes.truncate(20); // valid magic, broken body
        assert!(matches!(
            ImageRs.decode(&bytes, &DecodeOpts::default()),
            Err(MediaError::Decode(_)) | Err(MediaError::Read(_))
        ));
    }
}
