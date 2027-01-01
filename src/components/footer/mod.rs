mod view;

pub use view::above_zoom;
#[cfg(feature = "gallery")]
pub(crate) use view::count;

use iced::Element;
use iced::time::Instant;

use crate::app::Message;

pub(crate) fn view<'a>(
    dimensions: &str,
    file_size: &str,
    zoom: &str,
    position: &str,
    loading_since: Option<Instant>,
    star: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    view::footer(dimensions, file_size, zoom, position, loading_since, star)
}
