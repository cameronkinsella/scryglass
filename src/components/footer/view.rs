//! Footer widget: image info on the left, directory position on the right.

use iced::time::Instant;
use iced::widget::{button, container, row, space};
use iced::{Alignment, Element, Length};

use crate::app::{Message, ViewerMessage};
use crate::ui::{fit_labels, text, theme};

// The right end of the bar. The items have fixed widths, so the bar doesn't
// shift as their values change.
const ZOOM_WIDTH: f32 = 74.0;
const STAR_WIDTH: f32 = 33.0;
const POSITION_WIDTH: f32 = 70.0;
const SIDE_PADDING: f32 = 12.0;

/// Places `panel` so that it starts where the zoom button does.
pub fn above_zoom<'a>(
    panel: impl Into<Element<'a, Message>>,
    has_star: bool,
) -> Element<'a, Message> {
    let star = has_star.then(|| space::horizontal().width(STAR_WIDTH));
    row![
        space::horizontal(),
        container(panel).width(ZOOM_WIDTH),
        star,
        space::horizontal().width(POSITION_WIDTH),
    ]
    .padding([0.0, SIDE_PADDING])
    .into()
}

/// Render the footer bar. Items have minimum widths so positions stay
/// stable as values change.
pub fn footer<'a>(
    dimensions: &str,
    file_size: &str,
    zoom: &str,
    position: &str,
    loading_since: Option<Instant>,
    star: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    use crate::ui::icons;

    // Around the text of the two items below: the icon and some slack.
    const EXTRA: f32 = 20.0;

    let dimensions = format!(" {dimensions}");
    let dimensions_width = fit_labels(145.0, EXTRA, 13.0, [&dimensions]);
    let dimensions_item = row![icons::aspect_ratio().size(13), text(dimensions).size(13)]
        .align_y(Alignment::Center)
        .width(Length::Fixed(dimensions_width));

    let file_size = format!(" {file_size}");
    let file_size_width = fit_labels(90.0, EXTRA, 13.0, [&file_size]);
    let file_size_item = row![icons::hdd().size(13), text(file_size).size(13)]
        .align_y(Alignment::Center)
        .width(Length::Fixed(file_size_width));

    let zoom_item = container(
        button(
            row![icons::zoom_in().size(13), text(zoom.to_string()).size(13)]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .on_press(Message::Viewer(ViewerMessage::ToggleZoomSlider))
        .padding([2, 6])
        .style(theme::menu_item),
    )
    .width(ZOOM_WIDTH);

    let position_item = row![
        icons::images().size(13),
        text(format!(" {position}")).size(13),
    ]
    .align_y(Alignment::Center)
    .width(POSITION_WIDTH);

    // Loading indicator lives down here so it never covers the image.
    let loading_item: Element<'a, Message> = match loading_since {
        Some(since) => crate::ui::spinner::spinner_sized(since, 14.0),
        None => space::horizontal().width(Length::Fixed(14.0)).into(),
    };

    let bar = row![
        dimensions_item,
        file_size_item,
        space::horizontal(),
        loading_item,
        space::horizontal().width(Length::Fixed(14.0)),
        zoom_item,
        star.map(|star| container(star).width(STAR_WIDTH)),
        position_item,
    ]
    .align_y(Alignment::Center)
    .padding([4.0, SIDE_PADDING]);

    container(bar)
        .width(Length::Fill)
        .style(theme::surface)
        .into()
}

/// The footer of the gallery: only how many images there are.
#[cfg(feature = "gallery")]
pub(crate) fn count<'a>(images: usize) -> Element<'a, Message> {
    use crate::ui::icons;

    let count = row![
        icons::images().size(13),
        text(format!(" {images}")).size(13),
    ]
    .align_y(Alignment::Center);
    // As tall as the image footer, whose zoom button has padding of its own.
    let bar = row![space::horizontal(), container(count).padding([2, 0])]
        .align_y(Alignment::Center)
        .padding([4, 12]);
    container(bar)
        .width(Length::Fill)
        .style(theme::surface)
        .into()
}

#[cfg(test)]
mod tests {
    use super::footer;
    use crate::app::test_support::draw_at;
    use iced::time::Instant;
    use iced::window::RedrawRequest;
    use iced_test::simulator;

    #[test]
    fn shows_the_zoom_readout() {
        let mut ui = simulator(footer(
            "256 × 512 pixels",
            "1.2 MB",
            "100%",
            "3 / 10",
            None,
            None,
        ));
        assert!(ui.find("100%").is_ok());
    }

    #[test]
    fn a_loading_spinner_moves_nothing_and_only_it_asks_for_frames() {
        let since = Instant::now();
        let bar = |loading| footer("…", "…", "50%", "1 / 1", loading, None);
        let place = |loading| {
            let mut ui = simulator(bar(loading));
            [" …", "50%", " 1 / 1"].map(|label| ui.find(label).unwrap().bounds())
        };
        assert_eq!(place(Some(since)), place(None));
        assert_eq!(draw_at(bar(None), since).0, RedrawRequest::Wait);
        assert_ne!(draw_at(bar(Some(since)), since).0, RedrawRequest::Wait);
    }
}
