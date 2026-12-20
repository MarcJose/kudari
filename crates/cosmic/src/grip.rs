// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The lower edge of the window, which changes its height as with the windows of COSMIC. A surface of
//! the layer shell has no such edges by itself.

use cosmic::iced::advanced::widget::{Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, layout, mouse, renderer};
use cosmic::iced::{Event, Length, Rectangle, Size};
use cosmic::{Element, Renderer, Theme};

use crate::window::Message;

/// As much as the bar leaves free below its tabs.
const THICK: f32 = 4.0;

/// The strip at the edge.
pub struct Grip;

/// Whether the left button holds it.
#[derive(Default)]
struct Held(bool);

impl Held {
    /// What becomes of an event, with whether the pointer is over the strip.
    fn hear(&mut self, event: &Event, over: bool) -> Option<Message> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                self.0 = true;
                Some(Message::Grip(None))
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if self.0 => Some(Message::Grip(Some(position.y))),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if self.0 => {
                self.0 = false;
                Some(Message::GripLeft)
            }
            _ => None,
        }
    }
}

/// The height in percent of `most` that a window has whose lower edge is at `bottom`.
pub fn percent(bottom: f32, most: i32) -> i32 {
    let percent = (100.0 * bottom / most.max(1) as f32).round();
    (percent as i32).clamp(10, 100)
}

impl Widget<Message, Theme, Renderer> for Grip {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(THICK))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fixed(THICK))
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Held::default())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let held = tree.state.downcast_mut::<Held>();
        if let Some(message) = held.hear(event, cursor.is_over(layout.bounds())) {
            shell.publish(message);
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<Held>().0 || cursor.is_over(layout.bounds()) {
            mouse::Interaction::ResizingVertically
        } else {
            mouse::Interaction::None
        }
    }

    /// The edge looks like the bar that it is on.
    fn draw(
        &self,
        _: &Tree,
        _: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
    }
}

impl From<Grip> for Element<'_, Message> {
    fn from(grip: Grip) -> Self {
        Self::new(grip)
    }
}

#[cfg(test)]
mod tests {
    use cosmic::iced::Point;

    use super::*;

    #[test]
    fn only_a_drag_from_the_edge_counts() {
        let mut held = Held::default();
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let to = |y| {
            let position = Point::new(5.0, y);
            Event::Mouse(mouse::Event::CursorMoved { position })
        };
        assert!(held.hear(&to(300.0), true).is_none());
        assert!(held.hear(&press, false).is_none());
        assert!(held.hear(&to(300.0), true).is_none(), "from elsewhere");
        assert!(held.hear(&release, true).is_none());
        assert!(matches!(held.hear(&press, true), Some(Message::Grip(None))));
        // It goes on wherever the pointer is.
        assert!(matches!(held.hear(&to(700.0), false), Some(Message::Grip(Some(700.0)))));
        assert!(matches!(held.hear(&release, false), Some(Message::GripLeft)));
        assert!(held.hear(&to(300.0), true).is_none(), "let go");
    }

    #[test]
    fn heights_stay_within_the_screen() {
        assert_eq!(percent(504.0, 1000), 50);
        assert_eq!(percent(505.0, 1000), 51);
        assert_eq!(percent(-20.0, 1000), 10);
        assert_eq!(percent(1200.0, 1000), 100);
        assert_eq!(percent(0.0, 0), 10);
    }
}
