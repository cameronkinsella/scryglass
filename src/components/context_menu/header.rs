//! The menu's header, naming the file it acts on. For menus opened on a
//! thumbnail, where nothing else on screen says which file that is.

use std::io::Read;
use std::path::PathBuf;

use iced::widget::text::Wrapping;
use iced::widget::{column, container};
use iced::{Element, Length, Theme};

use crate::app::target::Target;
use crate::media::thumbs::{PREFIX_LEN, dimensions_from_prefix};
use crate::ui::cut_name::CutName;
use crate::ui::{self, text, theme};

pub const HEIGHT: f32 = 44.0;
const PADDING: f32 = 12.0;
const NAME_SIZE: f32 = 13.0;
const DETAILS_SIZE: f32 = 11.0;

/// What is known about the file so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Details {
    pub dimensions: Option<(u32, u32)>,
    pub size: Option<u64>,
    /// More may come, so a missing value shows as "…" and not at all otherwise.
    pub loading: bool,
}

impl Details {
    fn label(&self) -> String {
        let dimensions = self.dimensions.map(|(w, h)| ui::format_dimensions(w, h));
        let size = self.size.map(ui::format_file_size);
        [dimensions, size]
            .into_iter()
            .filter_map(|value| value.or_else(|| self.loading.then(|| "…".to_string())))
            .collect::<Vec<_>>()
            .join("  |  ")
    }
}

/// Read a file's details from disk, decoding no pixels.
pub async fn read(path: PathBuf) -> Details {
    let read = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&path).ok()?;
        let size = file.metadata().ok()?.len();
        let mut start = Vec::new();
        let _ = file.take(PREFIX_LEN as u64).read_to_end(&mut start);
        Some(Details {
            dimensions: dimensions_from_prefix(&path, &start),
            size: Some(size),
            loading: false,
        })
    });
    read.await.ok().flatten().unwrap_or_default()
}

/// The header for `file` in a menu `width` wide.
pub fn header<'a, M: 'a>(
    file: &Target,
    details: &Details,
    width: f32,
    theme: &Theme,
) -> Element<'a, M> {
    let name = CutName::new(file.name(), NAME_SIZE, width - 2.0 * PADDING);
    container(
        column![
            name.view(theme, Length::Shrink),
            text(details.label())
                .wrapping(Wrapping::None)
                .size(DETAILS_SIZE)
                .style(theme::secondary_text),
        ]
        .spacing(2),
    )
    .padding([0.0, PADDING])
    .width(Length::Fixed(width))
    .height(Length::Fixed(HEIGHT))
    .align_y(iced::Alignment::Center)
    .clip(true)
    .into()
}

#[cfg(test)]
mod tests {
    use iced::time::Instant;
    use iced_test::simulator;

    use super::*;
    use crate::app::test_support::draw_at;
    use crate::media::pipeline::Source;

    fn show(name: &str, details: Details) -> iced_test::Simulator<'static, ()> {
        let file = Target::thumbnail(Source::Fs, name.into());
        simulator(header(&file, &details, 220.0, &theme::dark()))
    }

    #[test]
    fn shows_the_name_dimensions_and_size() {
        let details = Details {
            dimensions: Some((4000, 3000)),
            size: Some(2 * 1024 * 1024),
            loading: false,
        };
        let mut ui = show("folder/photo.jpg", details);
        assert!(ui.find("photo.jpg").is_ok());
        assert!(ui.find("4000 × 3000 pixels  |  2.0 MB").is_ok());
    }

    #[test]
    fn a_missing_value_waits_only_while_loading() {
        let mut details = Details {
            size: Some(2048),
            loading: true,
            ..Details::default()
        };
        assert_eq!(details.label(), "…  |  2.0 KB");
        details.loading = false;
        assert_eq!(details.label(), "2.0 KB");
        assert_eq!(Details::default().label(), "");
    }

    #[tokio::test]
    async fn an_unreadable_file_has_no_details() {
        assert_eq!(read("nowhere.png".into()).await, Details::default());
    }

    #[tokio::test]
    async fn a_format_without_readable_dimensions_shows_only_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let drawing = dir.path().join("drawing.svg");
        std::fs::write(&drawing, "<svg width='4' height='3'/>").unwrap();
        for file in [
            drawing,
            // The dimensions in a camera RAW are those of its preview.
            #[cfg(feature = "raw")]
            crate::app::test_support::write_png(&dir, "a.nef", 4, 3),
        ] {
            let size = std::fs::metadata(&file).unwrap().len();
            let details = read(file).await;
            assert_eq!(details.dimensions, None);
            assert_eq!(details.size, Some(size));
            assert_eq!(details.label(), ui::format_file_size(size));
        }
    }

    #[test]
    fn a_long_name_keeps_its_ends() {
        let drawn = |start: &str, middle: &str, end: &str| {
            let name = format!("{start}{}{middle}{}{end}", "x".repeat(80), "x".repeat(80));
            let file = Target::thumbnail(Source::Fs, name.into());
            let header = header::<()>(&file, &Details::default(), 220.0, &theme::dark());
            draw_at(header, Instant::now()).1
        };
        let name = drawn("a", "b", "c.png");
        assert!(name == drawn("a", "-", "c.png"));
        assert!(name != drawn("-", "b", "c.png"));
        assert!(name != drawn("a", "b", "-.png"));
    }
}
