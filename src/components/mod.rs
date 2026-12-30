pub mod context_menu;
#[cfg(feature = "favorites")]
pub mod favorites;
#[cfg(not(feature = "favorites"))]
#[path = "favorites_stub.rs"]
pub mod favorites;
pub mod filmstrip;
#[cfg(feature = "folder-panel")]
pub mod folder_panel;
#[cfg(not(feature = "folder-panel"))]
#[path = "folder_panel_stub.rs"]
pub mod folder_panel;
pub mod footer;
#[cfg(feature = "gallery")]
pub mod gallery;
#[cfg(not(feature = "gallery"))]
#[path = "gallery_stub.rs"]
pub mod gallery;
pub mod help;
pub mod info_panel;
pub mod modal;
pub mod nav_slider;
pub mod settings;
pub mod toasts;
pub mod toolbar;
pub mod video_controls;
pub mod viewer;
pub mod zoom_slider;

pub(crate) fn empty<'a, Message: 'a>() -> iced::Element<'a, Message> {
    iced::widget::column![]
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .into()
}
