// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What lies around all of the window, and makes up for two things in the toolkit: a pointer that
//! is elsewhere, and heights that the window does not have. It also hears the shortcuts first.

use std::cell::RefCell;

use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, layout, mouse, overlay, renderer};
use cosmic::iced::core::clipboard::DndDestinationRectangles;
use cosmic::iced::{Event, Length, Rectangle, Size, Vector};
use cosmic::{Element, Renderer, Theme};

use crate::terminals::Terminals;
use crate::window::Message;

/// Of a pointer that left a surface of the layer shell, the toolkit keeps the last place. Hints and
/// buttons would go on as if it was still there.
///
/// When such a surface gets another size, the toolkit first says that it is as high as it is wide.
/// The programs in the terminals would get that size as well, and the tabs would jump.
pub struct Frame<'a> {
    pub inside: Element<'a, Message>,
    /// The height that the window asked for. Nothing for as much as there is.
    pub height: Option<f32>,
    /// While the search has the keyboard: they know the shortcuts, which its field would take as text.
    pub shortcuts: Option<&'a RefCell<Terminals>>,
}

/// The height for what is in the window, of which the toolkit says that it has `told`. There is
/// nothing to draw on below that.
fn height(told: f32, asked: Option<f32>) -> f32 {
    // With a scale, the window ends with a whole pixel, which can be a part of one more.
    asked.filter(|asked| told - asked > 1.0).unwrap_or(told)
}

/// Whether the size that the toolkit tells is the wrong one, which comes before the right one.
pub fn wrong(told: Size, asked: Option<f32>) -> bool {
    (told.width - told.height).abs() < 0.01 && asked.is_some_and(|asked| (asked - told.height).abs() > 1.0)
}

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

impl Widget<Message, Theme, Renderer> for Frame<'_> {
    fn size(&self) -> Size<Length> {
        self.inside.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.inside.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Left>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Left::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inside)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.inside));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let most = limits.max();
        let most = Size::new(most.width, height(most.height, self.height));
        let limits = layout::Limits::new(limits.min(), most);
        match tree.children.first_mut() {
            Some(tree) => self.inside.as_widget_mut().layout(tree, renderer, &limits),
            None => layout::Node::default(),
        }
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        if let Some(tree) = tree.children.first_mut() {
            self.inside.as_widget_mut().operate(tree, layout, renderer, operation);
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
        if self
            .shortcuts
            .is_some_and(|terminals| terminals.borrow_mut().shortcut(event))
        {
            shell.publish(Message::Effects);
            shell.capture_event();
            return;
        }
        let cursor = left.cursor(cursor);
        if let Some(tree) = tree.children.first_mut() {
            let inside = self.inside.as_widget_mut();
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
            let inside = self.inside.as_widget();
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
            let inside = self.inside.as_widget();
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
        let inside = self.inside.as_widget_mut();
        inside.overlay(tree, layout, renderer, viewport, translation)
    }

    fn drag_destinations(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        places: &mut DndDestinationRectangles,
    ) {
        if let Some(tree) = tree.children.first() {
            self.inside
                .as_widget()
                .drag_destinations(tree, layout, renderer, places);
        }
    }
}

impl<'a> From<Frame<'a>> for Element<'a, Message> {
    fn from(frame: Frame<'a>) -> Self {
        Self::new(frame)
    }
}

#[cfg(test)]
mod tests {
    use cosmic::iced::{Point, window};

    use super::*;

    #[test]
    fn a_height_that_nobody_asked_for_is_wrong() {
        assert_eq!(height(1152.0, Some(360.0)), 360.0);
        assert_eq!(height(360.4, Some(360.0)), 360.4);
        assert_eq!(height(680.0, None), 680.0, "as much as there is");
        assert_eq!(height(367.0, Some(374.0)), 367.0, "not there yet");
        assert!(wrong(Size::new(1152.0, 1152.0), Some(360.0)));
        assert!(wrong(Size::new(800.0, 800.0), Some(1000.0)));
        assert!(!wrong(Size::new(800.0, 800.0), Some(800.0)));
        assert!(!wrong(Size::new(800.0, 800.0), None));
        // Another size than a square is one that COSMIC gave the window.
        assert!(!wrong(Size::new(1152.0, 300.0), Some(360.0)));
    }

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
