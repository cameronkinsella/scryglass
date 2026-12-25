//! Modal dialogs: confirm-delete and rename. Rendered as a centered
//! card over a scrim. Keyboard viewer interactions are gated off in
//! `update()` while one is open.

use iced::widget::{button, center, column, container, row, text_input};
use iced::{Element, Length};

use crate::app::ModalMessage;
use crate::i18n::{fl, font};
use crate::ui::{text, theme};

/// Per-window ID so the rename input can be focused when the dialog opens,
/// without focusing other windows' rename fields.
pub fn rename_input_id(window: iced::window::Id) -> iced::widget::Id {
    iced::widget::Id::from(format!("rename-input-{window:?}"))
}

/// "Move to Recycle Bin?" confirmation.
pub fn confirm_delete<'a>(file_name: &str) -> Element<'a, ModalMessage> {
    let card = column![
        text(fl!("delete-title")).size(15),
        text(file_name.to_string())
            .size(13)
            .style(theme::secondary_text),
        row![
            button(text(fl!("delete-confirm")).size(13))
                .on_press(ModalMessage::ConfirmDeleteNow)
                .padding([5, 14])
                .style(button::danger),
            button(text(fl!("dialog-cancel")).size(13))
                .on_press(ModalMessage::Cancel)
                .padding([5, 14])
                .style(button::secondary),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .padding(18);

    overlay(card.into())
}

/// Inline rename dialog with a focused text input. `warning`, when present, is
/// shown under the field to flag an extension that misrepresents the file.
pub fn rename_dialog<'a>(
    window: iced::window::Id,
    input: &str,
    warning: Option<&str>,
) -> Element<'a, ModalMessage> {
    let field = text_input(&fl!("rename-placeholder"), input)
        .id(rename_input_id(window))
        .on_input(ModalMessage::RenameInput)
        .on_submit(ModalMessage::CommitRename)
        .font(font())
        .size(13)
        .width(Length::Fixed(280.0));

    let buttons = row![
        button(text(fl!("rename-confirm")).size(13))
            .on_press(ModalMessage::CommitRename)
            .padding([5, 14])
            .style(button::primary),
        button(text(fl!("dialog-cancel")).size(13))
            .on_press(ModalMessage::Cancel)
            .padding([5, 14])
            .style(button::secondary),
    ]
    .spacing(8);

    let mut items: Vec<Element<'a, ModalMessage>> =
        vec![text(fl!("rename-title")).size(15).into(), field.into()];
    if let Some(w) = warning {
        items.push(
            text(w.to_string())
                .size(11)
                .style(theme::secondary_text)
                .into(),
        );
    }
    items.push(buttons.into());

    let card = column(items).spacing(12).padding(18);

    overlay(card.into())
}

fn overlay(card: Element<'_, ModalMessage>) -> Element<'_, ModalMessage> {
    center(container(card).style(theme::panel))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::{confirm_delete, rename_dialog, rename_input_id};
    use iced_test::simulator;

    #[test]
    fn confirm_delete_names_the_file_and_offers_choices() {
        let mut ui = simulator(confirm_delete("photo.jpg"));
        assert!(ui.find("Move to Recycle Bin?").is_ok());
        assert!(ui.find("photo.jpg").is_ok());
        assert!(ui.find("Delete").is_ok());
        assert!(ui.find("Cancel").is_ok());
    }

    #[test]
    fn rename_dialog_builds_with_a_stable_input_id() {
        let window = iced::window::Id::unique();
        let _ = rename_input_id(window);
        let mut ui = simulator(rename_dialog(window, "photo.jpg", None));
        assert!(ui.find("Cancel").is_ok());
    }

    #[test]
    fn rename_dialog_shows_a_mismatch_warning() {
        let window = iced::window::Id::unique();
        let mut ui = simulator(rename_dialog(
            window,
            "photo.jpg",
            Some("Saving as .jpg, but PNG"),
        ));
        assert!(ui.find("Saving as .jpg, but PNG").is_ok());
    }
}
