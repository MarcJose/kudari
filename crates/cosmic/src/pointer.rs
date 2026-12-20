// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Keeps what is in the window from a pointer that is elsewhere.

use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, layout, mouse, overlay, renderer};
use cosmic::iced::{Event, Length, Rectangle, Size, Vector};
use cosmic::{Element, Renderer, Theme};

use crate::window::Message;

/// Of a pointer that left a surface of the layer shell, the toolkit keeps the last place. Hints and
/// buttons would go on as if it was still there.
pub struct Leaves<'a>(pub Element<'a, Message>);

/// Whether the pointer is elsewhere.
#[derive(Default)]
struct Left(bool);

impl Left {
    fn hear(&mut self, event: &Event) {
        match event {
            Event::Mouse(mouse::Event::CursorLeft) => self.0 = true,
            Event::Mouse(_) => self.0 = false,
            _ => {}
        }
    }

    fn cursor(&self, cursor: mouse::Cursor) -> mouse::Cursor {
        if self.0 { mouse::Cursor::Unavailable } else { cursor }
    }
}

impl Widget<Message, Theme, Renderer> for Leaves<'_> {
    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.0.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Left>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Left::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.0));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        match tree.children.first_mut() {
            Some(tree) => self.0.as_widget_mut().layout(tree, renderer, limits),
            None => layout::Node::default(),
        }
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        if let Some(tree) = tree.children.first_mut() {
            self.0.as_widget_mut().operate(tree, layout, renderer, operation);
        }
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
        let left = tree.state.downcast_mut::<Left>();
        left.hear(event);
        let cursor = left.cursor(cursor);
        if let Some(tree) = tree.children.first_mut() {
            let inside = self.0.as_widget_mut();
            inside.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let cursor = tree.state.downcast_ref::<Left>().cursor(cursor);
        tree.children.first().map_or_else(mouse::Interaction::default, |tree| {
            let inside = self.0.as_widget();
            inside.mouse_interaction(tree, layout, cursor, viewport, renderer)
        })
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
        let cursor = tree.state.downcast_ref::<Left>().cursor(cursor);
        if let Some(tree) = tree.children.first() {
            let inside = self.0.as_widget();
            inside.draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let tree = tree.children.first_mut()?;
        let inside = self.0.as_widget_mut();
        inside.overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a> From<Leaves<'a>> for Element<'a, Message> {
    fn from(leaves: Leaves<'a>) -> Self {
        Self::new(leaves)
    }
}

#[cfg(test)]
mod tests {
    use cosmic::iced::{Point, window};

    use super::*;

    #[test]
    fn a_pointer_that_left_is_nowhere_until_it_is_back() {
        let mut left = Left::default();
        let last = mouse::Cursor::Available(Point::new(5.0, 5.0));
        assert_eq!(left.cursor(last), last);
        left.hear(&Event::Mouse(mouse::Event::CursorLeft));
        assert_eq!(left.cursor(last), mouse::Cursor::Unavailable);
        left.hear(&Event::Window(window::Event::Focused));
        assert_eq!(left.cursor(last), mouse::Cursor::Unavailable);
        left.hear(&Event::Mouse(mouse::Event::CursorEntered));
        assert_eq!(left.cursor(last), last);
    }
}
