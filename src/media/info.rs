//! Curated EXIF metadata for the info panel.

use std::io::Cursor;

use exif::{In, Tag};

use crate::i18n::fl;

/// Extract a curated set of human-readable EXIF fields from a file prefix.
/// Returns them in display order, empty when there's no EXIF. The position
/// comes back as one field under `GPSLatitude`.
pub fn exif_fields(prefix: &[u8]) -> Vec<(Tag, String)> {
    let Ok(exif) = exif::Reader::new().read_from_container(&mut Cursor::new(prefix)) else {
        return Vec::new();
    };

    // In the order they should appear.
    const FIELDS: &[Tag] = &[
        Tag::Make,
        Tag::Model,
        Tag::LensModel,
        Tag::ExposureTime,
        Tag::FNumber,
        Tag::PhotographicSensitivity,
        Tag::FocalLength,
        Tag::DateTimeOriginal,
    ];

    let mut out: Vec<(Tag, String)> = FIELDS
        .iter()
        .filter_map(|tag| {
            let field = exif.get_field(*tag, In::PRIMARY)?;
            let value = field.display_value().with_unit(&exif).to_string();
            let value = value.trim_matches('"').trim().to_string();
            (!value.is_empty()).then_some((*tag, value))
        })
        .collect();

    // GPS as plain text, combining coordinate and hemisphere.
    let gps = |coord: Tag, hemisphere: Tag| -> Option<String> {
        let value = exif.get_field(coord, In::PRIMARY)?;
        let reference = exif
            .get_field(hemisphere, In::PRIMARY)
            .map(|f| f.display_value().to_string())
            .unwrap_or_default();
        Some(
            format!("{} {}", value.display_value(), reference.trim_matches('"'))
                .trim()
                .to_string(),
        )
    };
    if let (Some(lat), Some(lon)) = (
        gps(Tag::GPSLatitude, Tag::GPSLatitudeRef),
        gps(Tag::GPSLongitude, Tag::GPSLongitudeRef),
    ) {
        out.push((Tag::GPSLatitude, format!("{lat}, {lon}")));
    }

    out
}

/// The info panel's name for a field from [`exif_fields`].
pub fn exif_label(tag: Tag) -> String {
    match tag {
        Tag::Make => fl!("exif-camera-make"),
        Tag::Model => fl!("exif-camera-model"),
        Tag::LensModel => fl!("exif-lens"),
        Tag::ExposureTime => fl!("exif-exposure"),
        Tag::FNumber => fl!("exif-aperture"),
        Tag::PhotographicSensitivity => fl!("exif-iso"),
        Tag::FocalLength => fl!("exif-focal-length"),
        Tag::DateTimeOriginal => fl!("exif-taken"),
        Tag::GPSLatitude => fl!("exif-location"),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_exif_yields_nothing() {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        assert!(exif_fields(&out.into_inner()).is_empty());
    }

    #[test]
    fn garbage_yields_nothing() {
        assert!(exif_fields(b"not an image").is_empty());
    }
}
