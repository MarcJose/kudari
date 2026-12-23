// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The widget with the terminals of the tab in front: what the toolkit reports goes to the surface
//! of the core, and what that gives back is drawn here.

use std::any::Any;
use std::cell::RefCell;
use std::time::Instant;

use alacritty_terminal::vte::ansi::Rgb;
use cosmic::iced::advanced::widget::operation::{Operation, Outcome};
use cosmic::iced::advanced::widget::{Id, Tree, Widget};
use cosmic::iced::advanced::{
    Clipboard, InputMethod, Layout, Renderer as _, Shell, input_method, layout, mouse, renderer, text,
};
use cosmic::iced::clipboard::dnd::{self, DndAction, DndDestinationRectangle, DndEvent, DndSurface, OfferEvent};
use cosmic::iced::clipboard::mime::ClipboardStoreData;
use cosmic::iced::core::clipboard::{DndDestinationRectangles, DndSource, Kind};
use cosmic::iced::widget::shader;
use cosmic::iced::{
    Background, Border, Color, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, alignment, keyboard, window,
};
use cosmic::{Element, Renderer, Theme, theme};
use kudari_core::app::Effect;
use kudari_core::colors;
use kudari_core::dialogs::Dialog;
use kudari_core::driver;
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::render::Rect;
use kudari_core::runner::Runner;
use kudari_core::services::Selection;
use kudari_core::surface::{Motion, Pointer, Shape, Surface, Wheel};
use kudari_core::terminal;
use kudari_core::view::{Physical, WHEEL_NOTCH};
use kudari_freedesktop::Event as Desktop;
use serde_json::Value;

use crate::fonts::Choice;
use crate::frame;
use crate::gpu::Sheets;
use crate::keys;
use crate::post::Mail;
use crate::services::{BOARD, Copied, Cosmic, TEXTS};
use crate::window::Message;

/// The terminals and what they need of the toolkit. All of it lives on the thread of the window.
pub struct Terminals {
    pub surface: Surface<Cosmic>,
    sheets: Sheets,
    /// The modifiers held, which the events of the mouse do not tell.
    held: Modifiers,
    /// What the touchpad moved and no whole pixel yet.
    rest: f32,
    /// Where something that the user drags is over the terminals.
    dragged: Option<Point>,
    /// The families of fonts that a text over the terminals had. The toolkit wants their names
    /// for the whole life of the program.
    names: Vec<&'static str>,
    /// The theme that the colors and the fonts come from.
    theme: Theme,
    /// The height of the widget, below which the search and the tabs are.
    pub height: i32,
    /// It is another one than the window knows.
    pub resized: bool,
}

impl Terminals {
    pub fn new(runner: Runner<Cosmic>) -> Self {
        Self {
            surface: Surface::new(runner),
            sheets: Sheets::default(),
            held: Modifiers::NONE,
            rest: 0.0,
            dragged: None,
            names: Vec::new(),
            theme: theme::active(),
            height: 0,
            resized: false,
        }
    }

    /// Whether the theme is another one than before. The toolkit tells of some changes only
    /// itself, so this looks at each frame, which it draws for all of them.
    pub fn theme_changed(&mut self) -> bool {
        let now = theme::active();
        let changed = self.theme != now;
        self.theme = now;
        changed
    }

    pub fn read(&mut self, mail: Mail) -> Option<Dialog> {
        match mail {
            Mail::Terminal(event) => self.surface.runner.event(event),
            Mail::HintFiles(terminal, files) => self.surface.hint_files(terminal, files),
            Mail::Agent(agent, request, promise) => {
                let runner = &mut self.surface.runner;
                promise.keep(|| runner.agent_request(agent.as_deref(), request));
            }
            Mail::Asks(agent, caller) => return Dialog::agent(&self.surface.runner, &agent, caller.asker()),
            Mail::Left(agent) => self.surface.runner.update(|app| app.agent_gone(&agent)),
            Mail::Script(call) => call(&mut self.surface.runner),
            Mail::Lost => self.surface.forget(),
            // The window does these.
            Mail::Printed | Mail::Reader | Mail::Reads(..) => {}
            Mail::File(output, file) => {
                if let Some(file) = file {
                    driver::file_chosen(output.terminal, output.onwards, file);
                }
            }
            Mail::Desktop(Desktop::TrayActivated) => self.surface.runner.tray_activated(),
            Mail::Desktop(Desktop::Picked(entry)) => return self.surface.runner.pick(&entry, None),
        }
        None
    }

    /// The periodic look at the terminals.
    pub fn poll(&mut self) {
        if self.surface.poll(Instant::now()) {
            self.sheets.release();
        }
    }

    /// The window got the keyboard or lost it.
    pub fn focus(&mut self, focused: bool) {
        self.surface.runner.front().focus.set(focused);
        self.surface.focus(focused);
        self.surface.set_foreground(focused);
        if !focused {
            self.held = Modifiers::NONE;
        }
    }

    /// What the window has to do for the app, after the terminals did their part.
    pub fn effects(&mut self) -> Vec<Effect> {
        let mut left = Vec::new();
        loop {
            let effects = std::mem::take(&mut *self.surface.runner.front().effects.borrow_mut());
            if effects.is_empty() {
                return left;
            }
            for effect in effects {
                left.extend(self.surface.show(effect));
            }
        }
    }

    fn has_effects(&self) -> bool {
        !self.surface.runner.front().effects.borrow().is_empty()
    }

    /// Draws the frames that are due, for a surface of this size, if it is known. Gives whether
    /// there were any.
    fn paint(&mut self, size: Option<Size>, now: Instant) -> bool {
        let Some(ratio) = self.sheets.ratio() else {
            return false;
        };
        if let Some(size) = size {
            self.surface.set_sides(size.width.into(), size.height.into(), ratio);
        }
        if self.surface.next(now).is_some_and(|due| due <= now) {
            self.surface.tick(now);
        }
        if !self.surface.take_redraw() {
            return false;
        }
        let alive = self.surface.model().map(|model| model.terminals.clone());
        self.sheets.begin(&alive.unwrap_or_default());
        self.surface.frame(Sheets::MOST, |drawn| self.sheets.take(drawn));
        for shape in self.surface.shapes() {
            if let Shape::Text { choice, .. } = shape
                && self.name(&choice.family).is_none()
            {
                self.names.push(choice.family.leak());
            }
        }
        true
    }

    fn name(&self, family: &str) -> Option<&'static str> {
        self.names.iter().copied().find(|name| *name == family)
    }

    fn keyboard(&mut self, event: &keyboard::Event) {
        match event {
            keyboard::Event::KeyPressed {
                key,
                physical_key,
                location,
                modifiers,
                text,
                ..
            } => {
                // A modifier alone counts once it is held.
                if is_modifier(key) {
                    return;
                }
                self.surface.key(
                    keys::key(key, *location),
                    keys::physical(*physical_key, key, modifiers.shift()),
                    keys::held(*modifiers, *location),
                    text.as_deref().unwrap_or_default(),
                );
            }
            keyboard::Event::KeyReleased { key, .. } => {
                if !is_modifier(key) {
                    self.surface.key_up(self.held);
                }
            }
            keyboard::Event::ModifiersChanged(held) => {
                let held = keys::modifiers(*held);
                let before = std::mem::replace(&mut self.held, held);
                if held == before {
                    return;
                }
                if held.contains(before) {
                    self.surface.key(Key::Other, Physical::default(), held, "");
                } else {
                    self.surface.key_up(held);
                }
            }
        }
    }

    /// Runs the shortcut of a key that the search gets.
    pub fn shortcut(&mut self, event: &Event) -> bool {
        let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            location,
            modifiers,
            text,
            ..
        }) = event
        else {
            return false;
        };
        let typed = text.as_deref().and_then(|text| text.chars().next());
        let held = keys::held(*modifiers, *location);
        self.surface.shortcut_beside(keys::key(key, *location), held, typed)
    }

    /// An input method composes a text, or has it ready.
    fn compose(&mut self, event: &input_method::Event) {
        match event {
            input_method::Event::Preedit(text, _) => self.surface.compose(text),
            input_method::Event::Commit(text) => {
                self.surface.compose("");
                self.surface.commit(text);
            }
            input_method::Event::Opened | input_method::Event::Closed => self.surface.compose(""),
        }
    }

    /// The cell at which an input method composes, while the window has the keyboard.
    fn composes_at(&self) -> Option<Rectangle> {
        let cursor = self
            .surface
            .cursor()
            .filter(|_| self.surface.runner.front().focus.get())?;
        Some(Rectangle {
            x: cursor.x as f32,
            y: cursor.y as f32,
            width: cursor.width as f32,
            height: cursor.height as f32,
        })
    }

    /// Gives the place where the menu of a terminal has to open.
    fn mouse(&mut self, event: &mouse::Event, place: Option<Point>, inside: bool) -> Option<Point> {
        if matches!(event, mouse::Event::CursorLeft) {
            self.surface.left();
            return None;
        }
        let place = place?;
        let motion = Motion {
            x: place.x.into(),
            y: place.y.into(),
            held: self.held,
        };
        match event {
            mouse::Event::CursorMoved { .. } => self.surface.moved(motion),
            mouse::Event::ButtonPressed(button) => {
                if let Some(button) = self::button(*button).filter(|_| inside) {
                    self.surface.pressed(motion, button);
                }
            }
            mouse::Event::ButtonReleased(button) => {
                if self::button(*button).is_some() {
                    return self.surface.released(motion).then_some(place);
                }
            }
            mouse::Event::WheelScrolled { delta } if inside => {
                if let Some(wheel) = self.wheel(*delta) {
                    self.surface.turned(motion, wheel);
                }
            }
            _ => {}
        }
        None
    }

    /// Brings what was copied to the clipboard, and what is there to the terminals that asked.
    fn exchange(&mut self, clipboard: &mut dyn Clipboard) {
        for (copied, kind) in BOARD.take().into_iter().zip([Kind::Standard, Kind::Primary]) {
            if let Some(copied) = copied {
                clipboard.write_data(kind, ClipboardStoreData(Box::new(copied)));
            }
        }
        let pastes = self.surface.runner.front().pastes.take();
        for (terminal, source) in pastes {
            let text = clipboard.read(match source {
                Selection::Clipboard => Kind::Standard,
                Selection::Primary => Kind::Primary,
            });
            if let Some(text) = text {
                self.surface.runner.paste_text(terminal, text);
            }
        }
    }

    /// Lets the user drag selected text out of `window`. COSMIC has the mouse from here on.
    fn carry(&mut self, clipboard: &mut dyn Clipboard, window: window::Id) {
        let Some(text) = self.surface.take_carried() else {
            return;
        };
        clipboard.start_dnd(
            false,
            Some(DndSource::Surface(window)),
            None,
            Box::new(Copied { text, html: None }),
            DndAction::Copy,
        );
    }

    /// Something that the user drags is over the terminals, or they dropped it: files or text, from
    /// another program or from a terminal here. Gives the menu that has to open, and where.
    fn drag(&mut self, event: &OfferEvent<DndSurface>, corner: Point) -> Option<(Point, Value)> {
        match event {
            OfferEvent::Enter { x, y, .. } | OfferEvent::Motion { x, y } => {
                self.dragged = Some(Point::new(*x as f32 - corner.x, *y as f32 - corner.y));
            }
            OfferEvent::Data { data, mime_type } => {
                let place = self.dragged.take()?;
                let at = (place.x.into(), place.y.into());
                let text = String::from_utf8_lossy(data).into_owned();
                if mime_type == FILES {
                    let menu = self.surface.drop_files(at, terminal::dropped(&text));
                    return menu.map(|menu| (place, menu));
                }
                self.surface.drop_text(at, text);
            }
            // The data still comes after it left.
            _ => {}
        }
        None
    }

    /// Whether Shift is held.
    pub fn shifted(&self) -> bool {
        self.held.contains(Modifiers::SHIFT)
    }

    fn wheel(&mut self, delta: mouse::ScrollDelta) -> Option<Wheel> {
        match delta {
            mouse::ScrollDelta::Lines { y, .. } => {
                let angle = (y * WHEEL_NOTCH as f32).round() as i32;
                (angle != 0).then_some(Wheel::Angle(angle))
            }
            mouse::ScrollDelta::Pixels { y, .. } => {
                self.rest += y;
                let whole = self.rest.trunc();
                self.rest -= whole;
                (whole != 0.0).then_some(Wheel::Pixels(whole as i32))
            }
        }
    }
}

/// The periodic look at titles and monitors. As a message, it would make the toolkit draw the
/// window each time, also when all is as before.
#[derive(Default)]
pub struct Look {
    /// What the terminals left to do, once they were found.
    left: Option<bool>,
}

impl Operation<Message> for Look {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Message>)) {
        operate(self);
    }

    fn custom(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Any) {
        if let Some(terminals) = state.downcast_mut::<Terminals>() {
            terminals.poll();
            self.left = Some(terminals.has_effects() || terminals.surface.redraw());
        }
    }

    fn finish(&self) -> Outcome<Message> {
        match self.left {
            Some(false) => Outcome::None,
            Some(true) => Outcome::Some(Message::Effects),
            // No window shows them, or a dialog lies over them.
            None => Outcome::Some(Message::Poll),
        }
    }
}

fn is_modifier(key: &keyboard::Key) -> bool {
    use keyboard::key::Named;
    matches!(
        key,
        keyboard::Key::Named(Named::Shift | Named::Control | Named::Alt | Named::AltGraph | Named::Super | Named::Meta)
    )
}

fn button(button: mouse::Button) -> Option<MouseButton> {
    Some(match button {
        mouse::Button::Left => MouseButton::Left,
        mouse::Button::Middle => MouseButton::Middle,
        mouse::Button::Right => MouseButton::Right,
        _ => return None,
    })
}

fn color(Rgb { r, g, b }: Rgb, alpha: f64) -> Color {
    Color::from_rgba8(r, g, b, alpha as f32)
}

/// The files that a program lets the user drag, by their addresses.
const FILES: &str = "text/uri-list";

/// The name of the terminals for what the user drags.
const DROPS: u128 = 0x6b75_6461_7269;

/// The widget. It fills the room it gets.
pub struct View<'a> {
    pub window: window::Id,
    pub terminals: &'a RefCell<Terminals>,
    /// Not while a menu, a dialog or the search has the keys.
    pub takes_keys: bool,
    /// The height that the window asked for.
    pub height: Option<f32>,
}

impl View<'_> {
    fn shape(&self, renderer: &mut Renderer, bounds: Rectangle, shape: &Shape<Choice>) {
        let area = |rect: &Rect| Rectangle {
            x: bounds.x + rect.x as f32,
            y: bounds.y + rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        };
        let quad = |rect: &Rect, border| renderer::Quad {
            bounds: area(rect),
            border,
            ..renderer::Quad::default()
        };
        match shape {
            Shape::Fill {
                rect,
                radius,
                color: ink,
                alpha,
            } => {
                let border = Border {
                    radius: (*radius as f32).into(),
                    ..Border::default()
                };
                renderer.fill_quad(quad(rect, border), Background::Color(color(*ink, *alpha)));
            }
            Shape::Frame { rect, color: ink } => {
                let border = Border {
                    color: color(*ink, 1.0),
                    width: 1.0,
                    ..Border::default()
                };
                renderer.fill_quad(quad(rect, border), Background::Color(Color::TRANSPARENT));
            }
            Shape::Text {
                text: words,
                place,
                color: ink,
                choice,
            } => {
                let name = self.terminals.borrow().name(&choice.family);
                let (wide, high) = choice.text_size(words);
                let words = text::Text {
                    content: words.clone(),
                    // A bit more, or a text that just fits may break.
                    bounds: Size::new(wide as f32 + 1.0, high as f32),
                    size: Pixels(choice.size),
                    line_height: text::LineHeight::Absolute(Pixels(high as f32)),
                    font: name.map_or(Font::MONOSPACE, Font::with_name),
                    align_x: text::Alignment::Left,
                    align_y: alignment::Vertical::Top,
                    shaping: text::Shaping::Advanced,
                    wrapping: text::Wrapping::None,
                    ellipsize: text::Ellipsize::None,
                };
                let place = Point::new(bounds.x + place.0 as f32, bounds.y + place.1 as f32);
                text::Renderer::fill_text(renderer, words, place, color(*ink, 1.0), bounds);
            }
        }
    }
}

impl Widget<Message, Theme, Renderer> for View<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn operate(&mut self, _: &mut Tree, layout: Layout<'_>, _: &Renderer, operation: &mut dyn Operation) {
        operation.custom(None, layout.bounds(), &mut *self.terminals.borrow_mut());
    }

    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let mut terminals = self.terminals.borrow_mut();
        let now = Instant::now();
        match event {
            Event::Keyboard(event) if self.takes_keys => {
                terminals.keyboard(event);
                shell.capture_event();
            }
            Event::InputMethod(event) if self.takes_keys => {
                terminals.compose(event);
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(held)) => terminals.held = keys::modifiers(*held),
            Event::Mouse(event) => {
                let place = cursor
                    .position()
                    .map(|place| Point::new(place.x - bounds.x, place.y - bounds.y));
                let inside = cursor.is_over(bounds);
                if let Some(place) = terminals.mouse(event, place, inside) {
                    shell.publish(Message::TerminalMenu(place));
                }
                if inside && !self.takes_keys && matches!(event, mouse::Event::ButtonPressed(_)) {
                    shell.publish(Message::Searching(false));
                }
            }
            Event::Dnd(DndEvent::Offer(Some(DROPS), event)) => {
                if let Some((place, menu)) = terminals.drag(event, bounds.position()) {
                    shell.publish(Message::DropMenu(place, menu));
                }
                shell.capture_event();
            }
            Event::Window(window::Event::RedrawRequested(_)) => {
                if terminals.theme_changed() {
                    shell.publish(Message::Theme);
                }
                let height = bounds.height as i32;
                if terminals.height != height {
                    terminals.height = height;
                    terminals.resized = true;
                    shell.publish(Message::Effects);
                }
                let right = !frame::wrong(viewport.size(), self.height);
                if terminals.paint(right.then(|| bounds.size()), now) && terminals.surface.listens() {
                    shell.publish(Message::Read);
                }
                if self.takes_keys
                    && let Some(cursor) = terminals.composes_at()
                {
                    // Its list opens beside the cursor. What it composes, the terminals show.
                    shell.request_input_method::<String>(&InputMethod::Enabled {
                        cursor: cursor + Vector::new(bounds.x, bounds.y),
                        purpose: input_method::Purpose::Terminal,
                        preedit: None,
                    });
                }
            }
            _ => return,
        }
        terminals.carry(clipboard, self.window);
        terminals.exchange(clipboard);
        if terminals.has_effects() {
            shell.publish(Message::Effects);
        }
        if terminals.surface.redraw() {
            shell.request_redraw();
        }
        if let Some(due) = terminals.surface.next(now) {
            shell.request_redraw_at(window::RedrawRequest::At(due));
        }
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let (shapes, sheets, alpha) = {
            let terminals = self.terminals.borrow();
            let opacity = terminals.surface.runner.settings().opacity.clamp(0, 100);
            (
                terminals.surface.shapes(),
                terminals.sheets.clone(),
                f64::from(opacity) / 100.0,
            )
        };
        let paper = renderer::Quad {
            bounds,
            ..renderer::Quad::default()
        };
        renderer.fill_quad(paper, Background::Color(color(colors::active().background, alpha)));
        let sheets = shader(sheets);
        let frames: &dyn Widget<Message, Theme, Renderer> = &sheets;
        frames.draw(&Tree::new(frames), renderer, theme, style, layout, cursor, viewport);
        renderer.with_layer(bounds, |renderer| {
            for shape in &shapes {
                self.shape(renderer, bounds, shape);
            }
        });
    }

    fn drag_destinations(&self, _: &Tree, layout: Layout<'_>, _: &Renderer, places: &mut DndDestinationRectangles) {
        let bounds = layout.bounds();
        places.push(DndDestinationRectangle {
            id: DROPS,
            rectangle: dnd::Rectangle {
                x: bounds.x.into(),
                y: bounds.y.into(),
                width: bounds.width.into(),
                height: bounds.height.into(),
            },
            // The first of them that the program has.
            mime_types: [FILES].into_iter().chain(TEXTS).map(Into::into).collect(),
            actions: DndAction::Copy,
            preferred: DndAction::Copy,
        });
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        match self.terminals.borrow().surface.pointer() {
            Pointer::Arrow => mouse::Interaction::Idle,
            Pointer::Text => mouse::Interaction::Text,
            Pointer::Hand => mouse::Interaction::Pointer,
            Pointer::LeftRight => mouse::Interaction::ResizingHorizontally,
            Pointer::UpDown => mouse::Interaction::ResizingVertically,
        }
    }
}

impl<'a> From<View<'a>> for Element<'a, Message> {
    fn from(view: View<'a>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_that_finds_no_terminals_asks_the_window() {
        let mut look = Look::default();
        look.custom(None, Rectangle::default(), &mut "another widget");
        assert!(matches!(look.finish(), Outcome::Some(Message::Poll)));
        // With nothing to do, no message has the window drawn again.
        assert!(matches!(Look { left: Some(false) }.finish(), Outcome::None));
        assert!(matches!(
            Look { left: Some(true) }.finish(),
            Outcome::Some(Message::Effects)
        ));
    }
}
