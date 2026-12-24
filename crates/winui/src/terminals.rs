// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The surface with the terminals of the tab in front: what Windows reports goes to the surface of
//! the core, and what that gives back is drawn here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use alacritty_terminal::vte::ansi::Rgb;
use kudari_core::app::Effect;
use kudari_core::colors;
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::pane::Geometry;
use kudari_core::process::Signal;
use kudari_core::runner::Runner;
use kudari_core::sessions::TerminalId;
use kudari_core::surface::{Motion, Pointer, Shape, Surface, Wheel};
use kudari_core::view::{Physical, WHEEL_NOTCH};
use serde_json::Value;
use windows_canvas::{ColorF, DrawContext, Invalidator, Rect, RoundedRect};
use windows_numerics::Vector2;
use windows_reactor::{InputSystemCursorShape, LocalSender, PointerEventInfo};
use windows_text::TextLayout;

use crate::fonts::Choice;
use crate::gpu::{self, Buffers, Gpu};
use crate::input::{self, Input, Stroke};
use crate::post::{self, Mail, Timer};
use crate::services::Windows;
use crate::slide;
use crate::system::Handle;
use crate::window::Message;
use crate::{keys, reader, settings};

/// The signals that programs of Windows understand.
const SIGNALS: &[Signal] = &[Signal::Interrupt, Signal::Terminate, Signal::Kill];

/// The frame of a terminal on the graphics card.
#[derive(Default)]
struct Frame {
    buffers: Buffers,
    place: Geometry,
    corner: (f64, f64),
}

/// What the surface, the keys and the windows share. All of it lives on one thread.
pub struct Terminals {
    pub surface: Surface<Windows>,
    pub settings: Option<LocalSender<settings::Message>>,
    /// The settings wait for the keys of a shortcut.
    pub records: bool,
    sender: LocalSender<Message>,
    invalidator: Invalidator,
    gpu: Option<Gpu>,
    /// As drawn last, also of the terminals behind the tab in front: once they show again, the
    /// core draws only what changed since.
    frames: HashMap<TerminalId, Frame>,
    /// The size of the surface and the pixels of the screen for each of its own.
    sides: (f64, f64, f64),
    /// The window that has the keyboard, and where it was put last.
    input: Option<Handle>,
    followed: Option<(i32, i32)>,
    /// The first half of a sign beyond the basic plane, which arrives in two parts.
    half: Option<u16>,
    /// The key was used, so the character that Windows makes of it as well is not typed.
    used: bool,
    pointer: Pointer,
    /// When the timer rings.
    armed: Option<Instant>,
    painted: bool,
}

/// The state as the windows pass it around.
#[derive(Clone)]
pub struct Shared(Rc<RefCell<Terminals>>);

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Shared {
    pub fn new(terminals: Terminals) -> Self {
        Self(Rc::new(RefCell::new(terminals)))
    }

    pub fn with<T>(&self, action: impl FnOnce(&mut Terminals) -> T) -> T {
        let mut state = self.0.borrow_mut();
        let result = action(&mut state);
        state.announce();
        result
    }

    /// Reads the mail of the threads and the timers from now on.
    pub fn open_post(&self) {
        let shared = self.clone();
        post::open(move |mail| {
            // Windows may ask for something while the window moves, so nothing is in use then.
            if matches!(mail, Mail::Slide) {
                slide::step();
                return Ok(());
            }
            if shared.0.try_borrow_mut().is_err() {
                return Err(mail);
            }
            shared.with(|state| state.take(mail));
            Ok(())
        });
        let interval = self.with(|state| state.surface.runner.poll_interval());
        post::ring(Timer::Poll, interval);
    }

    /// As [`Self::with`], for what Windows may ask for at any time: nothing while the state is in
    /// use.
    pub fn try_with<T>(&self, action: impl FnOnce(&mut Terminals) -> T) -> Option<T> {
        let mut state = self.0.try_borrow_mut().ok()?;
        let result = action(&mut state);
        state.announce();
        Some(result)
    }
}

fn color(rgb: Rgb, alpha: f32) -> ColorF {
    let part = |channel: u8| f32::from(channel) / 255.0;
    ColorF {
        r: part(rgb.r),
        g: part(rgb.g),
        b: part(rgb.b),
        a: alpha,
    }
}

fn area(left: f64, top: f64, width: f64, height: f64) -> Rect {
    Rect::from_xywh(left as f32, top as f32, width as f32, height as f32)
}

impl Terminals {
    pub fn new(runner: Runner<Windows>, sender: LocalSender<Message>, invalidator: Invalidator) -> Self {
        Self {
            surface: Surface::new(runner),
            settings: None,
            records: false,
            sender,
            invalidator,
            gpu: None,
            frames: HashMap::new(),
            sides: (0.0, 0.0, 1.0),
            input: None,
            followed: None,
            half: None,
            used: false,
            pointer: Pointer::Text,
            armed: None,
            painted: false,
        }
    }

    /// Shows what changed. The rest that the app asked for meanwhile comes to the window as
    /// a message, after this call is over.
    fn announce(&mut self) {
        let (drawn, others) = {
            let mut effects = self.surface.runner.front().effects.borrow_mut();
            let mut drawn = Vec::new();
            effects.retain(|effect| {
                if let Effect::Repaint(terminal) = effect {
                    drawn.push(*terminal);
                }
                !matches!(effect, Effect::Repaint(_))
            });
            (drawn, !effects.is_empty())
        };
        for terminal in &drawn {
            self.surface.output(*terminal);
        }
        if !drawn.is_empty() {
            self.read();
        }
        if others {
            let _ = self.sender.send(Message::Effects);
        }
        let pointer = self.surface.pointer();
        if pointer != self.pointer {
            self.pointer = pointer;
            let _ = self.sender.send(Message::Pointer(shape(pointer)));
        }
        if self.surface.take_redraw() {
            self.invalidator.invalidate();
        }
        self.arm();
    }

    /// Has the timer ring when something changes with the time. One that rings too early for it
    /// only asks again.
    fn arm(&mut self) {
        let now = Instant::now();
        match self.surface.next(now) {
            Some(next) if self.armed.is_none_or(|armed| next < armed) => {
                self.armed = Some(next);
                post::ring(Timer::Tick, next.saturating_duration_since(now));
            }
            None if self.armed.take().is_some() => post::silence(Timer::Tick),
            _ => {}
        }
    }

    /// Takes what comes without the window knowing of it.
    fn take(&mut self, mail: Mail) {
        match mail {
            Mail::Terminal(event) => self.surface.runner.event(event),
            Mail::Input(input) => self.hear(input),
            Mail::HintFiles(terminal, files) => self.surface.hint_files(terminal, files),
            Mail::Timer(Timer::Poll) => {
                if self.surface.poll(Instant::now()) {
                    // Hidden for long: the graphics card gets its memory back.
                    self.gpu = None;
                    self.frames.clear();
                }
                post::ring(Timer::Poll, self.surface.runner.poll_interval());
            }
            Mail::Agent(agent, request, promise) => {
                promise.keep(|| self.surface.runner.agent_request(Some(&agent), request));
            }
            Mail::Script(call) => call(&mut self.surface.runner),
            Mail::Left(agent) => self.surface.runner.update(|app| app.agent_gone(&agent)),
            Mail::Draw => self.redraw(),
            Mail::Open => {
                if !self.surface.runner.app().window_visible() {
                    self.surface.runner.toggle_window();
                }
            }
            // The mail never gets here.
            Mail::Slide => {}
            Mail::Timer(_) => {
                self.armed = None;
                self.surface.tick(Instant::now());
            }
        }
    }

    pub fn redraw(&self) {
        self.invalidator.invalidate();
    }

    pub fn input(&self) -> Option<Handle> {
        self.input
    }

    pub fn invalidator(&self) -> Invalidator {
        self.invalidator.clone()
    }

    /// Whether the graphics card draws the terminals, if there is one.
    pub fn on_card(&self) -> bool {
        kudari_core::terminal::Options::from_settings(self.surface.runner.settings()).gpu
    }

    /// The settings changed, which the surface has taken already.
    pub fn settings_changed(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.text_changed();
        }
        if let Some(settings) = &self.settings {
            let _ = settings.send(settings::Message::Changed);
        }
    }

    /// The size of the surface, of which the width is that of the window, and the pixels of the
    /// screen for each of its own.
    pub fn sides(&self) -> (f64, f64, f64) {
        self.sides
    }

    /// The menu of the terminal at a place of the surface.
    pub fn menu(&mut self, x: f64, y: f64) -> Value {
        self.surface.menu((x, y), SIGNALS)
    }
}

/// The drawing.
impl Terminals {
    pub fn draw(&mut self, context: &DrawContext) -> windows_canvas::Result<()> {
        let sides = (context.width.into(), context.height.into(), f64::from(context.scale()));
        if sides != self.sides {
            self.sides = sides;
            let _ = self.sender.send(Message::Surface);
        }
        let alpha = self.surface.runner.settings().opacity.clamp(0, 100) as f32 / 100.0;
        context.clear(color(colors::active().background, alpha));
        if context.device_changed() || self.gpu.is_none() {
            self.gpu = Some(Gpu::new(context)?);
            self.frames.clear();
            self.surface.forget();
        }
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let model = self.surface.model();
        let frames = &mut self.frames;
        frames.retain(|terminal, _| model.is_some_and(|model| model.terminals.contains(terminal)));
        let mut shown = Vec::new();
        let mut result = Ok(());
        self.surface.frame(gpu::MOST, |drawn| {
            shown.push(drawn.terminal);
            let frame = frames.entry(drawn.terminal).or_default();
            (frame.place, frame.corner) = (drawn.place, drawn.corner);
            let taken = if let Some(quads) = drawn.sheet {
                frame.buffers.take(gpu, quads, drawn.whole, drawn.place.pixel_ratio)
            } else {
                frame.buffers = Buffers::default();
                Ok(())
            };
            if taken.is_err() {
                result = taken;
            }
        });
        result?;
        let target = gpu.begin(context)?;
        for frame in shown.iter().filter_map(|terminal| self.frames.get(terminal)) {
            target.draw(&frame.buffers, &frame.place, frame.corner);
        }
        drop(target);
        for shape in self.surface.shapes() {
            draw_shape(context, &shape)?;
        }
        self.follow();
        if !self.painted && !shown.is_empty() {
            self.painted = true;
            kudari_core::timing::mark("painted");
        }
        Ok(())
    }

    /// Puts the window with the keyboard at the cursor, for the lists of input methods.
    fn follow(&mut self) {
        let Some((cursor, input)) = self.surface.cursor().zip(self.input) else {
            return;
        };
        let ratio = self.sides.2;
        let place = ((cursor.x * ratio) as i32, (cursor.y * ratio) as i32);
        if self.followed != Some(place) {
            self.followed = Some(place);
            input::follow(input, place.0, place.1, (cursor.height * ratio) as i32);
        }
    }
}

fn draw_shape(context: &DrawContext, shape: &Shape<Choice>) -> windows_canvas::Result<()> {
    let brush = |rgb: Rgb, alpha: f64| context.create_solid_brush(color(rgb, alpha as f32));
    match shape {
        Shape::Fill {
            rect,
            radius,
            color,
            alpha,
        } => {
            let (rect, brush) = (area(rect.x, rect.y, rect.width, rect.height), brush(*color, *alpha)?);
            if *radius > 0.0 {
                let radius = *radius as f32;
                let rounded = RoundedRect {
                    rect,
                    radius_x: radius,
                    radius_y: radius,
                };
                context.fill_rounded_rect(&rounded, &brush);
            } else {
                context.fill_rect(&rect, &brush);
            }
        }
        // In the middle of its line.
        Shape::Frame { rect, color } => {
            let rect = area(rect.x + 0.5, rect.y + 0.5, rect.width - 1.0, rect.height - 1.0);
            context.draw_rect(&rect, &brush(*color, 1.0)?, 1.0);
        }
        Shape::Text {
            text,
            place,
            color,
            choice,
        } => {
            let layout = TextLayout::new(text, &choice.format(), 10_000.0, 10_000.0);
            let place = Vector2::new(place.0 as f32, place.1 as f32);
            context.draw_text_layout(place, &layout, &brush(*color, 1.0)?);
        }
    }
    Ok(())
}

/// The keyboard.
impl Terminals {
    /// What the window with the keyboard hears.
    pub fn hear(&mut self, input: Input) {
        match input {
            Input::Ready(window) => {
                self.input = Some(window);
                self.followed = None;
                self.redraw();
            }
            Input::Key(stroke) => self.key(&stroke),
            Input::Up(held) => self.surface.key_up(held),
            Input::Character(unit) => self.character(unit),
            Input::Composing(text) => self.surface.compose(&text),
            Input::Composed(text) => self.surface.commit(&text),
            Input::Focus(focused) => self.surface.focus(focused),
            Input::Asked => self.read(),
        }
    }

    fn key(&mut self, stroke: &Stroke) {
        let Stroke {
            key,
            held,
            typed,
            sign,
            physical,
            altgr,
        } = stroke;
        let (key, held) = (*key, *held);
        self.used = false;
        self.surface.touched(held);
        let types = typed.chars().next().is_some_and(|character| !character.is_control());
        let both = held.contains(Modifiers::CONTROL | Modifiers::ALT);
        // Plain characters come on their own, after dead keys and the like, and so do those of
        // AltGr, which Windows reports as Ctrl and Alt.
        let plain = !held.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
        if (both && types && *altgr) || (plain && matches!(key, Key::Character(_))) {
            return;
        }
        // Windows makes a character of the key all the same, except with Alt alone.
        let follows = types && (held.contains(Modifiers::CONTROL) || !held.contains(Modifiers::ALT));
        if self.surface.shortcut(key, held, *sign) {
            self.used = follows;
        } else if !(both && types) {
            self.used = follows;
            self.surface.type_key(key, *physical, held, typed);
        }
    }

    fn character(&mut self, unit: u16) {
        if std::mem::take(&mut self.used) {
            return;
        }
        let units = match (self.half.take(), unit) {
            (None, 0xd800..=0xdbff) => {
                self.half = Some(unit);
                return;
            }
            (Some(first), 0xdc00..=0xdfff) => vec![first, unit],
            _ => vec![unit],
        };
        let text = String::from_utf16_lossy(&units);
        let Some(character) = text.chars().next().filter(|character| !character.is_control()) else {
            return;
        };
        let upper = character.to_uppercase().next().unwrap_or(character);
        self.surface
            .type_key(Key::Character(upper), Physical::default(), Modifiers::NONE, &text);
    }

    /// Passes the terminal with the keyboard on to a screen reader, if there is one.
    pub fn read(&self) {
        let Some(input) = self.input.filter(|_| reader::asked()) else {
            return;
        };
        if let Some(screen) = self.surface.screen_text() {
            reader::keep(screen);
            input::read(input);
        }
    }
}

fn motion(info: &PointerEventInfo) -> Motion {
    Motion {
        x: info.x,
        y: info.y,
        held: keys::modifiers(info.modifiers),
    }
}

fn shape(pointer: Pointer) -> InputSystemCursorShape {
    match pointer {
        Pointer::Arrow => InputSystemCursorShape::Arrow,
        Pointer::Text => InputSystemCursorShape::IBeam,
        Pointer::Hand => InputSystemCursorShape::Hand,
        Pointer::LeftRight => InputSystemCursorShape::SizeWestEast,
        Pointer::UpDown => InputSystemCursorShape::SizeNorthSouth,
    }
}

/// The mouse. Each tells whether Windows has nothing left to do.
impl Terminals {
    pub fn pressed(&mut self, info: &PointerEventInfo) -> bool {
        let button = if info.is_right_button_pressed {
            MouseButton::Right
        } else if info.is_middle_button_pressed {
            MouseButton::Middle
        } else {
            MouseButton::Left
        };
        self.surface.pressed(motion(info), button);
        if button == MouseButton::Right {
            // The menu opens as the button goes up, with what it shows by then.
            let _ = self.sender.send(Message::TerminalMenu(info.x, info.y));
        }
        button != MouseButton::Right
    }

    pub fn moved(&mut self, info: &PointerEventInfo) -> bool {
        self.surface.moved(motion(info));
        false
    }

    pub fn left(&mut self, _: &PointerEventInfo) -> bool {
        self.surface.left();
        false
    }

    pub fn released(&mut self, info: &PointerEventInfo) -> bool {
        !self.surface.released(motion(info))
    }

    pub fn turned(&mut self, info: &PointerEventInfo) -> bool {
        if !info.is_horizontal_mouse_wheel {
            // A notch of Windows is 120, as in the core.
            let angle = info.wheel_delta * WHEEL_NOTCH as i32 / 120;
            self.surface.turned(motion(info), Wheel::Angle(angle));
        }
        true
    }
}
