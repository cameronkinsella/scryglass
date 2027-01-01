//! Keeps the keyboard in the panel's filter, and takes the keys that move
//! through the list before the filter sees them.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer, text};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key as Pressed, Modifiers};
use iced::widget::{TextInput, text_input};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme};

use super::{Key, Message};

/// Wrap the filter. It has the focus for as long as it exists.
pub(super) fn keep_keyboard<'a>(filter: TextInput<'a, Message>) -> Element<'a, Message> {
    Element::new(KeepKeyboard {
        filter: filter.into(),
    })
}

struct KeepKeyboard<'a> {
    filter: Element<'a, Message>,
}

#[derive(Default)]
struct State {
    /// A key has been pressed since the panel opened. Until then, repeats
    /// belong to the key that opened it.
    pressed: bool,
}

fn list_key(key: &Pressed) -> Option<Key> {
    let Pressed::Named(key) = key else {
        return None;
    };
    Some(match key {
        Named::ArrowUp => Key::Up,
        Named::ArrowDown => Key::Down,
        Named::PageUp => Key::PageUp,
        Named::PageDown => Key::PageDown,
        Named::ArrowRight => Key::LookInside,
        Named::ArrowLeft => Key::GoUp,
        Named::Enter => Key::Open,
        Named::Escape => Key::Close,
        _ => return None,
    })
}

impl Widget<Message, Theme, Renderer> for KeepKeyboard<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.filter)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.filter));
    }

    fn size(&self) -> Size<Length> {
        self.filter.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let filter = self.filter.as_widget_mut();
        filter.layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        type Filter = text_input::State<<Renderer as text::Renderer>::Paragraph>;

        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat,
            ..
        }) = event
        {
            let state = tree.state.downcast_mut::<State>();
            state.pressed |= !repeat;
            if !state.pressed {
                shell.capture_event();
                return;
            }
            let key = if modifiers.is_empty() {
                list_key(key)
            } else {
                let opens = *modifiers == Modifiers::COMMAND && *key == Named::Enter.into();
                opens.then_some(Key::OpenListed)
            };
            if let Some(key) = key {
                let moves = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
                if !repeat || moves {
                    shell.publish(Message::Key(key));
                }
                shell.capture_event();
                return;
            }
        }

        let filter = &mut tree.children[0];
        let focus = filter.state.downcast_mut::<Filter>();
        if !focus.is_focused() {
            focus.focus();
        }
        self.filter.as_widget_mut().update(
            filter, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let filter = self.filter.as_widget();
        filter.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let filter = self.filter.as_widget();
        filter.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let filter = self.filter.as_widget_mut();
        filter.operate(&mut tree.children[0], layout, renderer, operation);
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{button, column, text_input};
    use iced_test::{Simulator, simulator};

    use super::*;

    fn ui<'a>() -> Simulator<'a, Message> {
        let filter = text_input("filter", "").on_input(Message::Filter);
        simulator(column![
            keep_keyboard(filter),
            button("row").on_press(Message::Key(Key::Close))
        ])
    }

    fn press(key: impl Into<Pressed>, modifiers: Modifiers, repeat: bool) -> Event {
        let key = key.into();
        let text = match &key {
            Pressed::Character(c) => Some(c.clone()),
            _ => None,
        };
        Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers,
            text,
            repeat,
        })
    }

    fn character(c: &str, repeat: bool) -> Event {
        press(Pressed::Character(c.into()), Modifiers::empty(), repeat)
    }

    fn named(key: Named) -> Event {
        press(Pressed::Named(key), Modifiers::empty(), false)
    }

    fn sent(ui: Simulator<'_, Message>) -> Vec<Message> {
        ui.into_messages().collect()
    }

    #[test]
    fn typing_goes_to_the_filter_without_a_click() {
        let mut ui = ui();
        let status = ui.simulate([character("a", false)]);
        assert_eq!(status, [iced::event::Status::Captured]);
        assert!(matches!(&sent(ui)[..], [Message::Filter(text)] if text == "a"));
    }

    #[test]
    fn a_click_elsewhere_does_not_take_the_keyboard_away() {
        let mut ui = ui();
        ui.simulate([character("a", false)]);
        ui.click("row").unwrap();
        ui.simulate([character("b", false)]);
        let messages = sent(ui);
        assert!(matches!(messages.last(), Some(Message::Filter(_))));
        assert_eq!(messages.len(), 3);
    }

    #[test]
    fn list_keys_never_reach_the_filter_or_the_app() {
        let keys = [
            (Named::ArrowUp, Key::Up),
            (Named::ArrowDown, Key::Down),
            (Named::PageUp, Key::PageUp),
            (Named::PageDown, Key::PageDown),
            (Named::ArrowRight, Key::LookInside),
            (Named::ArrowLeft, Key::GoUp),
            (Named::Enter, Key::Open),
            (Named::Escape, Key::Close),
        ];
        for (pressed, expected) in keys {
            let mut ui = ui();
            let status = ui.simulate([named(pressed)]);
            assert_eq!(status, [iced::event::Status::Captured]);
            let messages = sent(ui);
            assert!(matches!(&messages[..], [Message::Key(key)] if *key == expected));
        }
    }

    #[test]
    fn holding_a_key_repeats_only_what_moves_the_selection() {
        let mut ui = ui();
        for key in [
            Named::ArrowDown,
            Named::PageDown,
            Named::ArrowRight,
            Named::Enter,
        ] {
            ui.simulate([
                named(key),
                press(Pressed::Named(key), Modifiers::empty(), true),
            ]);
        }
        let messages = sent(ui);
        let count = |wanted| {
            let is_wanted = |m: &&Message| matches!(m, Message::Key(key) if *key == wanted);
            messages.iter().filter(is_wanted).count()
        };
        assert_eq!(count(Key::Down), 2);
        assert_eq!(count(Key::PageDown), 2);
        assert_eq!(count(Key::LookInside), 1);
        assert_eq!(count(Key::Open), 1);
    }

    #[test]
    fn the_key_that_opened_the_panel_is_not_typed_while_held() {
        let mut ui = ui();
        ui.simulate([character("b", true), character("b", true)]);
        ui.simulate([character("x", false), character("x", true)]);
        let messages = sent(ui);
        assert_eq!(messages.len(), 2);
        assert!(matches!(&messages[0], Message::Filter(text) if text == "x"));
    }

    #[test]
    fn arrows_with_a_modifier_edit_the_filter() {
        let mut ui = ui();
        let status = ui.simulate([press(
            Pressed::Named(Named::ArrowLeft),
            Modifiers::SHIFT,
            false,
        )]);
        assert_eq!(status, [iced::event::Status::Captured]);
        assert!(sent(ui).is_empty());
    }

    #[test]
    fn enter_with_the_command_key_opens_the_listed_folder() {
        let enter = |modifiers| {
            let mut ui = ui();
            ui.simulate([press(Pressed::Named(Named::Enter), modifiers, false)]);
            sent(ui)
        };
        let opened = enter(Modifiers::COMMAND);
        assert!(matches!(opened[..], [Message::Key(Key::OpenListed)]));
        assert!(enter(Modifiers::COMMAND | Modifiers::SHIFT).is_empty());
    }

    #[test]
    fn other_shortcuts_pass_through() {
        let mut ui = ui();
        let status = ui.simulate([named(Named::F11)]);
        assert_eq!(status, [iced::event::Status::Ignored]);
    }
}
