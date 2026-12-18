// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The terminals of the tab in front, all on one surface, with their keys and the mouse.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Rgb;
use kudari_core::app::{Effect, Model};
use kudari_core::canvas::Glyphs;
use kudari_core::colors;
use kudari_core::fonts::{Cell, Fonts};
use kudari_core::frames::Look;
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::menus;
use kudari_core::options::Options;
use kudari_core::pacing::{Blink, Pace};
use kudari_core::pane::{At, Geometry, Pane, Scrolled, Search, State, Underline};
use kudari_core::process::Signal;
use kudari_core::runner::Runner;
use kudari_core::screen::{Screen, Shown};
use kudari_core::services::{Selection, Themes};
use kudari_core::sessions::{Orientation, TerminalId};
use kudari_core::shortcuts::Shortcuts;
use kudari_core::terminal::{self, SCROLLBAR_WIDTH};
use kudari_core::view::{Effect as Left, Physical, WHEEL_NOTCH};
use serde_json::Value;
use windows_canvas::{ColorF, DrawContext, Invalidator, Rect, RoundedRect};
use windows_numerics::Vector2;
use windows_reactor::{ComponentCompletion, InputSystemCursorShape, LocalSender, PointerEventInfo};
use windows_text::TextLayout;

use crate::fonts::{Choice, WindowsFonts};
use crate::gpu::{self, Buffers, Gpu};
use crate::input::{self, Input, Stroke};
use crate::post::{self, Mail, Timer};
use crate::services::Windows;
use crate::system::{self, Handle};
use crate::window::Message;
use crate::{keys, reader, settings};

/// How near to a splitter the mouse takes it.
const REACH: f64 = 3.0;
/// How long the new size of a terminal and the lines that scrolled in show.
const SIZE: Duration = Duration::from_secs(1);
const MARK: Duration = Duration::from_millis(250);

/// The signals that programs of Windows understand.
const SIGNALS: &[Signal] = &[Signal::Interrupt, Signal::Terminate, Signal::Kill];

/// A terminal as it shows.
struct Terminal {
    pane: Pane,
    screen: Screen,
    glyphs: Glyphs<WindowsFonts>,
    buffers: Buffers,
    choice: Choice,
    cell: Cell,
    /// The sides of the text, and its corner on the surface.
    place: Geometry,
    corner: (f64, f64),
    /// Whether its tab is in front.
    shown: bool,
    /// Columns and lines, once the program has them.
    size: Option<(u16, u16)>,
    /// Whether the numbers of the links show.
    hints: bool,
    link: Option<Underline>,
    state: Option<State>,
    /// The lines that scrolled in, marked until then.
    mark: Option<(Scrolled, Instant)>,
    /// Where the matches of a search lie in the history, from 0 to 1.
    matches: Vec<f64>,
}

impl Terminal {
    fn new(choice: Choice, cell: Cell) -> Self {
        Self {
            pane: Pane::default(),
            screen: Screen::default(),
            glyphs: Glyphs::new(Fonts::new(WindowsFonts::new(&choice))),
            buffers: Buffers::default(),
            choice,
            cell,
            place: Geometry::default(),
            corner: (0.0, 0.0),
            shown: false,
            size: None,
            hints: false,
            link: None,
            state: None,
            mark: None,
            matches: Vec::new(),
        }
    }

    /// The place of the scrollbar on the surface: left, top, width and height.
    fn bar(&self, at_left: bool) -> (f64, f64, f64, f64) {
        let width = terminal::scrollbar_space();
        let left = if at_left {
            self.corner.0 - width
        } else {
            self.corner.0 + self.place.width
        };
        (left, self.corner.1, width, self.place.height)
    }

    fn inside(&self, x: f64, y: f64) -> (f64, f64) {
        (x - self.corner.0, y - self.corner.1)
    }
}

/// A terminal that lights up, as for a bell.
struct Flash {
    terminal: TerminalId,
    color: Rgb,
    alpha: f32,
    /// Nothing for one that stays.
    until: Option<Instant>,
}

/// What the mouse holds.
#[derive(Clone, Copy)]
enum Drag {
    Splitter {
        index: usize,
        orientation: Orientation,
        from: (f64, f64),
    },
    Scrollbar(TerminalId),
    Text(TerminalId, MouseButton),
}

/// Counts the clicks at one place.
#[derive(Default)]
struct Clicks {
    last: Option<(Instant, f64, f64, MouseButton)>,
    count: i32,
}

impl Clicks {
    fn add(&mut self, x: f64, y: f64, button: MouseButton) -> i32 {
        let again = self.last.is_some_and(|(when, left, top, before)| {
            before == button
                && when.elapsed() < system::double_click_time()
                && (left - x).abs() <= 4.0
                && (top - y).abs() <= 4.0
        });
        self.count = if again { self.count % 3 + 1 } else { 1 };
        self.last = Some((Instant::now(), x, y, button));
        self.count
    }
}

/// What the surface, the keys and the windows share. All of it lives on one thread.
pub struct Terminals {
    pub runner: Runner<Windows>,
    pub model: Option<Model>,
    pub settings: Option<LocalSender<settings::Message>>,
    /// The program has the keyboard, in the terminals or in a window of its own.
    pub foreground: bool,
    /// While an edge is dragged, the programs keep their size: each change would draw the prompt
    /// anew.
    pub paused: bool,
    sender: LocalSender<Message>,
    /// Brings messages from other threads.
    completion: ComponentCompletion<Message>,
    invalidator: Invalidator,
    panes: HashMap<TerminalId, Terminal>,
    active: Option<TerminalId>,
    shortcuts: Shortcuts,
    options: Options,
    gpu: Option<Gpu>,
    /// The size of the surface and the pixels of the screen for each of its own.
    surface: (f64, f64, f64),
    /// The window that has the keyboard, and where it was put last.
    input: Option<Handle>,
    followed: Option<(i32, i32)>,
    /// What an input method composes.
    preedit: String,
    /// The first half of a sign beyond the basic plane, which arrives in two parts.
    half: Option<u16>,
    /// The key was used, so the character that Windows makes of it as well is not typed.
    used: bool,
    clicks: Clicks,
    drag: Option<Drag>,
    pointer: Option<(f64, f64)>,
    shape: InputSystemCursorShape,
    flash: Option<Flash>,
    resized: Option<Instant>,
    blink: Blink,
    pace: Pace,
    /// When output that had to wait gets its frame.
    due: Option<Instant>,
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
            if shared.0.try_borrow_mut().is_err() {
                return Err(mail);
            }
            shared.with(|state| state.take(mail));
            Ok(())
        });
        let interval = self.with(|state| state.runner.poll_interval());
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

/// A color of the settings, else that of the desktop.
fn setting_color(text: &str, fallback: Rgb) -> Rgb {
    colors::parse_color(text).unwrap_or(fallback)
}

impl Terminals {
    pub fn new(
        runner: Runner<Windows>,
        sender: LocalSender<Message>,
        completion: ComponentCompletion<Message>,
        invalidator: Invalidator,
    ) -> Self {
        let shortcuts = Shortcuts::load(kudari_core::runner::Front::store(runner.front()));
        Self {
            runner,
            model: None,
            settings: None,
            foreground: true,
            paused: false,
            sender,
            completion,
            invalidator,
            panes: HashMap::new(),
            active: None,
            shortcuts,
            options: terminal::options().unwrap_or_default(),
            gpu: None,
            surface: (0.0, 0.0, 1.0),
            input: None,
            followed: None,
            preedit: String::new(),
            half: None,
            used: false,
            clicks: Clicks::default(),
            drag: None,
            pointer: None,
            shape: InputSystemCursorShape::IBeam,
            flash: None,
            resized: None,
            blink: Blink::new(Instant::now()),
            pace: Pace::default(),
            due: None,
            armed: None,
            painted: false,
        }
    }

    /// Draws what changed. The rest that the app asked for meanwhile comes to the window as
    /// a message, after this call is over.
    fn announce(&mut self) {
        let (drawn, others) = {
            let mut effects = self.runner.front().effects.borrow_mut();
            let before = effects.len();
            effects.retain(|effect| !matches!(effect, Effect::Repaint(_)));
            (effects.len() < before, !effects.is_empty())
        };
        if drawn {
            self.output();
            self.read();
        }
        if others {
            let _ = self.sender.send(Message::Effects);
        }
        self.arm();
    }

    /// Has the timer ring when something changes with the time. One that rings too early for it
    /// only asks again.
    fn arm(&mut self) {
        let now = Instant::now();
        match self.next(now) {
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
            Mail::Terminal(event) => self.runner.event(event),
            Mail::Input(input) => self.hear(input),
            Mail::Timer(Timer::Poll) => {
                self.runner.poll();
                post::ring(Timer::Poll, self.runner.poll_interval());
            }
            Mail::Draw => self.invalidator.invalidate(),
            Mail::Timer(_) => {
                self.armed = None;
                self.tick(Instant::now());
            }
        }
    }

    pub fn input(&self) -> Option<Handle> {
        self.input
    }

    pub fn active(&self) -> Option<TerminalId> {
        self.active
    }

    /// The settings changed.
    pub fn apply_settings(&mut self) {
        self.options = terminal::options().unwrap_or_default();
        self.shortcuts = Shortcuts::load(kudari_core::runner::Front::store(self.runner.front()));
        if let Some(gpu) = &mut self.gpu {
            gpu.text_changed();
        }
        self.fit();
        if let Some(settings) = &self.settings {
            let _ = settings.send(settings::Message::Changed);
        }
    }

    /// The width of the surface, and with that of the window.
    pub fn width(&self) -> f64 {
        self.surface.0
    }

    /// Gives the app the size of the surface.
    pub fn fit(&mut self) {
        let (width, height, ratio) = self.surface;
        if width > 0.0 {
            let settings = self.runner.settings();
            let cell = Choice::new(settings, &self.options, 0).cell(settings.line_spacing, ratio);
            self.runner
                .set_geometry(width as i32, height as i32, cell.width, cell.height);
        }
    }

    /// Brings the terminals in line with the tab in front.
    pub fn arrange(&mut self) {
        let model = self.runner.model();
        self.panes.retain(|terminal, _| model.terminals.contains(terminal));
        for terminal in self.panes.values_mut() {
            terminal.shown = false;
        }
        let ratio = self.surface.2;
        if let Some((layout, active)) = &model.layout {
            self.active = Some(*active);
            let settings = self.runner.settings();
            let bar = terminal::scrollbar_space();
            let left = if settings.scroll_bar_position == "left" {
                bar
            } else {
                0.0
            };
            for (id, rect) in &layout.terminals {
                let zoom = model.font_zoom.iter().find(|(terminal, _)| terminal == id);
                let choice = Choice::new(settings, &self.options, zoom.map_or(0, |(_, zoom)| *zoom));
                let cell = choice.cell(settings.line_spacing, ratio);
                let terminal = self
                    .panes
                    .entry(*id)
                    .or_insert_with(|| Terminal::new(choice.clone(), cell));
                if terminal.choice != choice {
                    terminal.glyphs = Glyphs::new(Fonts::new(WindowsFonts::new(&choice)));
                    terminal.choice = choice;
                }
                terminal.cell = cell;
                terminal.shown = true;
                terminal.corner = (f64::from(rect.x) + left, rect.y.into());
                terminal.place = Geometry {
                    width: (f64::from(rect.width) - bar).max(0.0),
                    height: rect.height.into(),
                    cell_width: cell.width,
                    cell_height: cell.height,
                    pixel_ratio: ratio,
                };
            }
        }
        self.model = Some(model);
        self.resize();
        self.invalidator.invalidate();
    }

    /// Gives the programs the size of their terminals.
    pub fn resize(&mut self) {
        if self.paused || self.surface.0 <= 0.0 {
            return;
        }
        let mut changed = false;
        for (id, terminal) in self.panes.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let place = &terminal.place;
            if place.width <= place.cell_width || place.height <= place.cell_height {
                continue;
            }
            let (columns, lines) = place.grid();
            if terminal.size != Some((columns, lines))
                && let Some(backend) = terminal::backend(*id)
            {
                backend.resize(columns, lines, place.cell_width as u16, place.cell_height as u16);
                changed |= terminal.size.replace((columns, lines)).is_some();
            }
        }
        if changed && self.runner.settings().show_size_hint {
            self.resized = Some(Instant::now() + SIZE);
        }
    }

    /// Runs `action` on a terminal and carries out what it leaves to the interface.
    fn on(&mut self, id: TerminalId, action: impl FnOnce(&mut Terminal, &At) -> Vec<Left>) {
        let Some(terminal) = self.panes.get_mut(&id) else {
            return;
        };
        let at = At {
            terminal: id,
            keyboard: self.runner.app().accepts_keyboard(id),
            geometry: terminal.place,
            services: self.runner.front(),
        };
        let left = action(terminal, &at);
        self.carry_out(id, left);
    }

    /// Carries out what the pane of a terminal leaves to the interface.
    fn carry_out(&mut self, id: TerminalId, left: Vec<Left>) {
        for effect in left {
            match effect {
                Left::Paste { selection } => {
                    let source = if selection {
                        Selection::Primary
                    } else {
                        Selection::Clipboard
                    };
                    self.runner.paste(id, source);
                }
                Left::Scroll(lines) => self.scroll(id, |pane, at| pane.scroll(at, lines)),
                Left::Hints(shown) => {
                    if let Some(terminal) = self.panes.get_mut(&id)
                        && terminal.hints != shown
                    {
                        terminal.hints = shown;
                        self.invalidator.invalidate();
                    }
                }
                Left::SelectionMode(_) | Left::Refresh | Left::Repaint => self.invalidator.invalidate(),
                // The pane did these.
                Left::Type(_)
                | Left::Write(_)
                | Left::OpenLink(_)
                | Left::OpenLook(_)
                | Left::Copy(_)
                | Left::CopyPrimary(_) => {}
            }
        }
    }

    /// Runs `action` where it leaves nothing to the interface, and shows what it changed.
    fn act<T: Default>(&mut self, id: TerminalId, action: impl FnOnce(&mut Pane, &At) -> T) -> T {
        let mut result = T::default();
        self.on(id, |terminal, at| {
            result = action(&mut terminal.pane, at);
            vec![Left::Repaint]
        });
        result
    }

    fn scroll(&mut self, id: TerminalId, action: impl FnOnce(&mut Pane, &At) -> Option<Scrolled>) {
        let scrolled = self.act(id, action);
        if let Some(scrolled) = scrolled.filter(|_| self.runner.settings().highlight_scrolled_lines)
            && let Some(terminal) = self.panes.get_mut(&id)
        {
            terminal.mark = Some((scrolled, Instant::now() + MARK));
        }
    }

    /// An action of the menus for the terminal itself. False for one that takes the search bar.
    pub fn action(&mut self, id: TerminalId, action: &str) -> bool {
        let bold = self.runner.settings().bold_intense;
        match action {
            "edit_copy" => {
                self.act(id, |pane, at| pane.copy(at, bold));
            }
            "edit_paste" => self.runner.paste(id, Selection::Clipboard),
            "paste-selection" => self.runner.paste(id, Selection::Primary),
            "edit_select_all" => self.act(id, |pane, at| pane.select_all(at)),
            "select-line" => self.act(id, |pane, at| pane.select_line(at)),
            "select-mode" => self.on(id, |terminal, at| terminal.pane.toggle_selection_mode(at)),
            "clear-scrollback" => self.act(id, |pane, at| pane.clear_scrollback(at)),
            _ => return false,
        }
        true
    }

    /// Searches a terminal, and tells whether the pattern is there. While it is typed, only what
    /// lies near counts, and nothing means that the rest decides.
    pub fn find(&mut self, id: TerminalId, pattern: &str, how: Search, way: Way) -> Option<bool> {
        let found = self.act(id, |pane, at| match way {
            _ if pattern.is_empty() => {
                pane.clear_search();
                Some(true)
            }
            Way::Typed => pane.find_near(at, pattern, how),
            Way::Backwards => Some(pane.find(at, pattern, true, how)),
            Way::Forwards => Some(pane.find(at, pattern, false, how)),
        });
        self.find_matches(id);
        found
    }

    fn find_matches(&mut self, id: TerminalId) {
        let Some(terminal) = self.panes.get_mut(&id) else {
            return;
        };
        let rows = terminal.place.height.max(1.0) as usize;
        let at = At {
            terminal: id,
            keyboard: true,
            geometry: terminal.place,
            services: self.runner.front(),
        };
        terminal.matches = terminal.pane.search_lines(&at, rows).unwrap_or_default();
    }

    /// The search bar closed.
    pub fn end_search(&mut self, id: TerminalId) {
        self.act(id, Pane::end_search);
        if let Some(terminal) = self.panes.get_mut(&id) {
            terminal.matches.clear();
        }
    }

    /// Files for the numbers of the links, which a look on another thread found.
    pub fn hint_files(&mut self, id: TerminalId, found: kudari_core::pane::HintFiles) {
        self.act(id, |pane, _| pane.hint_files(found));
    }

    /// The text of dropped files or of a dropped text.
    pub fn dropped(&mut self, paths: &str) {
        if let Some(id) = self.active.filter(|id| self.runner.app().accepts_keyboard(*id)) {
            terminal::send_paths(id, paths, false);
        }
    }

    /// The menu of the terminal in front with a place on the surface.
    pub fn menu(&mut self, x: f64, y: f64) -> Value {
        let states = self.runner.action_states();
        let (mut link, mut can_copy) = (String::new(), false);
        if let Some(id) = self.hit(x, y) {
            self.on(id, |terminal, at| {
                let point = terminal.inside(x, y);
                can_copy = terminal.pane.has_selection(at);
                link = terminal.pane.link(at, point, true).map_or_default(|link| link.target);
                Vec::new()
            });
        }
        let terminal = menus::Terminal {
            link: &link,
            can_copy,
            signals: SIGNALS,
        };
        menus::terminal_menu(&terminal, &states)
    }
}

/// Where a search goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The pattern is being typed.
    Typed,
    Forwards,
    Backwards,
}

/// What changes with time.
impl Terminals {
    /// The program asks for a frame after output.
    pub fn output(&mut self) {
        let rate = self.runner.settings().output_frame_rate;
        let now = Instant::now();
        match self.pace.wait(now, rate) {
            None => self.invalidator.invalidate(),
            Some(wait) => self.due = Some(now + wait),
        }
    }

    pub fn highlight(&mut self, terminal: TerminalId, persistent: bool) {
        let settings = self.runner.settings();
        let time = Duration::from_millis(u64::try_from(settings.terminal_highlight_duration).unwrap_or(0));
        let alpha = settings.terminal_highlight_opacity as f32;
        let accent = self
            .runner
            .front()
            .palette(None)
            .map_or_default(|palette| palette.highlight);
        self.light_up(terminal, &accent, alpha, (!persistent).then_some(time));
    }

    /// Shows that the keyboard of a terminal is locked.
    fn blocked(&mut self, terminal: TerminalId) {
        let settings = self.runner.settings();
        let time = Duration::from_millis(u64::try_from(settings.keyboard_block_duration).unwrap_or(0));
        let (color, alpha) = (
            settings.keyboard_block_color.clone(),
            settings.keyboard_block_opacity as f32,
        );
        self.light_up(terminal, &color, alpha, Some(time));
    }

    fn light_up(&mut self, terminal: TerminalId, color: &str, alpha: f32, time: Option<Duration>) {
        if time.is_some_and(|time| time.is_zero()) {
            return;
        }
        self.flash = Some(Flash {
            terminal,
            color: setting_color(color, colors::active().foreground),
            alpha,
            until: time.map(|time| Instant::now() + time),
        });
        self.invalidator.invalidate();
    }

    pub fn remove_highlight(&mut self) {
        self.flash = None;
        self.invalidator.invalidate();
    }

    /// Whether the cursor hides now, and how long that stays so.
    fn blinking(&self, now: Instant) -> (bool, Option<Duration>) {
        let blinks = self
            .active
            .and_then(|id| self.panes.get(&id))
            .and_then(|terminal| terminal.state)
            .is_some_and(|state| state.blinks);
        if !blinks || !self.foreground || !self.runner.app().window_visible() {
            return (false, None);
        }
        let rest = u64::try_from(self.runner.settings().cursor_blink_timeout).unwrap_or(0);
        self.blink
            .hides(now, system::blink_time().unwrap_or_default(), Duration::from_secs(rest))
    }

    /// When something changes next without anyone doing something.
    fn next(&self, now: Instant) -> Option<Instant> {
        let marks = self.panes.values().filter_map(|terminal| terminal.mark.as_ref());
        marks
            .map(|(_, until)| *until)
            .chain(self.blinking(now).1.map(|wait| now + wait))
            .chain(self.flash.as_ref().and_then(|flash| flash.until))
            .chain(self.resized)
            .chain(self.due)
            .min()
    }

    /// The time of [`Self::next`] came.
    fn tick(&mut self, now: Instant) {
        for terminal in self.panes.values_mut() {
            terminal.mark = terminal.mark.take().filter(|(_, until)| *until > now);
        }
        self.flash = self
            .flash
            .take()
            .filter(|flash| flash.until.is_none_or(|until| until > now));
        self.resized = self.resized.filter(|until| *until > now);
        self.due = self.due.filter(|due| *due > now);
        self.invalidator.invalidate();
    }
}

/// The drawing.
impl Terminals {
    pub fn draw(&mut self, context: &DrawContext) -> windows_canvas::Result<()> {
        let surface = (context.width.into(), context.height.into(), f64::from(context.scale()));
        if surface != self.surface {
            self.surface = surface;
            let _ = self.sender.send(Message::Surface);
        }
        let settings = self.runner.settings();
        let alpha = settings.opacity.clamp(0, 100) as f32 / 100.0;
        let bold_intense = settings.bold_intense;
        let scheme = colors::active();
        context.clear(color(scheme.background, alpha));
        if context.device_changed() || self.gpu.is_none() {
            self.gpu = Some(Gpu::new(context)?);
            for terminal in self.panes.values_mut() {
                terminal.buffers = Buffers::default();
                terminal.screen.forget();
            }
        }
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let hides = self.blinking(Instant::now()).0;
        for (id, terminal) in self.panes.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let Some(backend) = terminal::backend(*id) else {
                continue;
            };
            self.runner.painted(*id);
            let active = self.active == Some(*id);
            let badge = self.options.badge.as_ref().map(|badge| backend.badge(&badge.format));
            let state = State::of(&backend.lock());
            if active && terminal.state.is_none_or(|before| before.cursor != state.cursor) {
                self.blink.wake(Instant::now());
            }
            terminal.state = Some(state);
            let shown = Shown {
                look: Look {
                    place: terminal.place,
                    ascent: terminal.cell.ascent,
                    bold_intense,
                    focused: active && self.foreground,
                },
                options: &self.options,
                scheme: &scheme,
                badge: badge.as_deref(),
                cursor_hidden: active && hides,
                hints: terminal.hints,
                opaque: alpha >= 1.0,
                most: gpu::MOST,
            };
            // A panic here closes this terminal, and the others go on.
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                terminal
                    .screen
                    .draw(|| backend.lock(), &mut terminal.pane, &mut terminal.glyphs, &shown)
            }));
            let Ok(outcome) = outcome else {
                terminal::fail(*id);
                continue;
            };
            if let Some(words) = outcome.words {
                let id = *id;
                let at = At {
                    terminal: id,
                    keyboard: true,
                    geometry: terminal.place,
                    services: self.runner.front(),
                };
                let completion = self.completion.clone();
                terminal.pane.look_for_hint_files(&at, words, move |files| {
                    let _ = completion.complete_with(move || Message::HintFiles(id, files));
                });
            }
            if outcome.ready {
                let ratio = terminal.place.pixel_ratio;
                terminal
                    .buffers
                    .take(gpu, terminal.screen.quads(), outcome.whole, ratio)?;
            } else {
                terminal.buffers = Buffers::default();
            }
        }
        let frame = gpu.begin(context)?;
        for terminal in self.panes.values().filter(|terminal| terminal.shown) {
            frame.draw(&terminal.buffers, &terminal.place, terminal.corner);
        }
        drop(frame);
        self.decorate(context)?;
        self.follow();
        if !self.painted && self.panes.values().any(|terminal| terminal.state.is_some()) {
            self.painted = true;
            kudari_core::timing::mark("painted");
        }
        Ok(())
    }

    /// Draws what lies over the terminals and between them.
    fn decorate(&self, context: &DrawContext) -> windows_canvas::Result<()> {
        let settings = self.runner.settings();
        let scheme = colors::active();
        let (paper, ink) = (scheme.background, scheme.foreground);
        let palette = self.runner.front().palette(None);
        let accent = palette.map_or(ink, |palette| setting_color(&palette.highlight, ink));
        let brush = |rgb: Rgb, alpha: f32| context.create_solid_brush(color(rgb, alpha));
        let fill = |left: f64, top: f64, width: f64, height: f64, rgb: Rgb, alpha: f32| -> windows_canvas::Result<()> {
            context.fill_rect(&area(left, top, width, height), &brush(rgb, alpha)?);
            Ok(())
        };
        let handles = self.model.as_ref().and_then(|model| model.layout.as_ref());
        for handle in handles.into_iter().flat_map(|(layout, _)| &layout.handles) {
            let rect = handle.rect;
            fill(
                rect.x.into(),
                rect.y.into(),
                rect.width.into(),
                rect.height.into(),
                ink,
                0.25,
            )?;
        }
        for (id, terminal) in self.panes.iter().filter(|(_, terminal)| terminal.shown) {
            let active = self.active == Some(*id);
            let (left, top) = terminal.corner;
            let (width, height) = (terminal.place.width, terminal.place.height);
            if let Some(line) = terminal.link {
                fill(left + line.x, top + line.y, line.width, 1.0, ink, 1.0)?;
            }
            if let Some((mark, _)) = &terminal.mark {
                fill(left, top + mark.y, 3.0, mark.height, accent, 1.0)?;
            }
            self.scrollbar(context, terminal)?;
            let bar = terminal::scrollbar_space();
            let start = if settings.scroll_bar_position == "left" {
                left - bar
            } else {
                left
            };
            let whole = (start, top, width + bar, height);
            if settings.dim_inactive && !active {
                let alpha = settings.dim_value.clamp(0, 255) as f32 / 255.0;
                fill(whole.0, whole.1, whole.2, whole.3, Rgb { r: 0, g: 0, b: 0 }, alpha)?;
            }
            if settings.border_when_active && active && self.foreground {
                let line = brush(setting_color(&settings.focus_border_color, accent), 1.0)?;
                context.draw_rect(
                    &area(whole.0 + 0.5, whole.1 + 0.5, whole.2 - 1.0, whole.3 - 1.0),
                    &line,
                    1.0,
                );
            }
            if let Some(flash) = self.flash.as_ref().filter(|flash| flash.terminal == *id) {
                fill(whole.0, whole.1, whole.2, whole.3, flash.color, flash.alpha)?;
            }
            if active && !self.preedit.is_empty() {
                let (x, y) = Self::cursor(terminal);
                let layout = TextLayout::new(&self.preedit, &terminal.choice.format(), 10_000.0, 10_000.0);
                let wide = f64::from(layout.metrics().width_including_trailing_whitespace);
                fill(x, y, wide, terminal.place.cell_height, paper, 1.0)?;
                context.draw_text_layout(Vector2::new(x as f32, y as f32), &layout, &brush(ink, 1.0)?);
                fill(x, y + terminal.place.cell_height - 1.0, wide, 1.0, ink, 1.0)?;
            }
            if let Some((columns, lines)) = terminal.size.filter(|_| self.resized.is_some()) {
                let text = format!("{columns} \u{d7} {lines}");
                let layout = TextLayout::new(&text, &terminal.choice.format(), 10_000.0, 10_000.0);
                let metrics = layout.metrics();
                let (wide, high) = (f64::from(metrics.width) + 24.0, f64::from(metrics.height) + 12.0);
                let (x, y) = (left + (width - wide) / 2.0, top + (height - high) / 2.0);
                let plate = RoundedRect {
                    rect: area(x, y, wide, high),
                    radius_x: 4.0,
                    radius_y: 4.0,
                };
                context.fill_rounded_rect(&plate, &brush(ink, 0.85)?);
                context.draw_text_layout(
                    Vector2::new((x + 12.0) as f32, (y + 6.0) as f32),
                    &layout,
                    &brush(paper, 1.0)?,
                );
            }
        }
        Ok(())
    }

    /// The scrollbar as Windows draws its own: a thin line that grows under the pointer.
    fn scrollbar(&self, context: &DrawContext, terminal: &Terminal) -> windows_canvas::Result<()> {
        let settings = self.runner.settings();
        let Some(state) = terminal.state else {
            return Ok(());
        };
        let (left, top, width, height) = terminal.bar(settings.scroll_bar_position == "left");
        if width <= 0.0 {
            return Ok(());
        }
        let ink = colors::active().foreground;
        if !terminal.matches.is_empty() {
            let alpha = settings.search_line_opacity.clamp(0, 100) as f32 / 100.0;
            let marks = setting_color(&settings.search_line_color, Rgb { r: 255, g: 255, b: 0 });
            let brush = context.create_solid_brush(color(marks, alpha))?;
            for place in &terminal.matches {
                let line = area(left + 2.0, top + (place * height).floor(), width - 4.0, 1.0);
                context.fill_rect(&line, &brush);
            }
        }
        let (position, size) = state.scrollbar();
        if size >= 1.0 {
            return Ok(());
        }
        let held = matches!(self.drag, Some(Drag::Scrollbar(_)));
        let near = self
            .pointer
            .is_some_and(|(x, y)| (left..left + width).contains(&x) && (top..top + height).contains(&y));
        let thick = if held || near { 6.0 } else { 2.0 };
        let long = (size * height).max(30.0);
        let room = height - 4.0;
        let thumb = RoundedRect {
            rect: area(
                left + (SCROLLBAR_WIDTH - thick) / 2.0,
                top + 2.0 + (position * room).min(room - long).max(0.0),
                thick,
                long,
            ),
            radius_x: (thick / 2.0) as f32,
            radius_y: (thick / 2.0) as f32,
        };
        context.fill_rounded_rect(&thumb, &context.create_solid_brush(color(ink, 0.55))?);
        Ok(())
    }

    /// The corner of the cell with the cursor on the surface.
    fn cursor(terminal: &Terminal) -> (f64, f64) {
        let Some(state) = terminal.state else {
            return terminal.corner;
        };
        let (columns, lines) = terminal.size.unwrap_or((1, 1));
        let origin = terminal.place.origin(columns.into(), lines.into());
        (
            terminal.corner.0 + origin.0 + state.cursor.column.0 as f64 * terminal.place.cell_width,
            terminal.corner.1 + origin.1 + state.cursor_line() as f64 * terminal.place.cell_height,
        )
    }

    /// Puts the window with the keyboard at the cursor, for the lists of input methods.
    fn follow(&mut self) {
        let Some((terminal, input)) = self.active.and_then(|id| self.panes.get(&id)).zip(self.input) else {
            return;
        };
        let ratio = self.surface.2;
        let (x, y) = Self::cursor(terminal);
        let place = ((x * ratio) as i32, (y * ratio) as i32);
        let height = (terminal.place.cell_height * ratio) as i32;
        if self.followed != Some(place) {
            self.followed = Some(place);
            input::follow(input, place.0, place.1, height);
        }
    }
}

/// The keyboard.
impl Terminals {
    /// What the window with the keyboard hears.
    pub fn hear(&mut self, input: Input) {
        match input {
            Input::Ready(window) => {
                self.input = Some(window);
                self.followed = None;
                self.invalidator.invalidate();
            }
            Input::Key(stroke) => self.key(&stroke),
            Input::Up(held) => {
                if let Some(id) = self.active {
                    self.on(id, |_, _| vec![Left::Hints(false)]);
                }
                self.hover(held);
            }
            Input::Character(unit) => self.character(unit),
            Input::Composing(text) => {
                self.preedit = text;
                self.invalidator.invalidate();
            }
            Input::Composed(text) => {
                if let Some(id) = self.active {
                    self.typed();
                    self.on(id, |terminal, at| terminal.pane.commit(at, &text));
                }
            }
            Input::Focus(focused) => {
                self.blink.wake(Instant::now());
                if let Some(id) = self.active {
                    self.act(id, |pane, at| pane.focus(at, focused));
                }
            }
            Input::Asked => self.read(),
        }
    }

    /// The user typed, so the answer shows at once.
    fn typed(&mut self) {
        let now = Instant::now();
        self.blink.wake(now);
        self.pace.input(now);
        self.invalidator.invalidate();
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
        self.typed();
        self.hover(held);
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
        if let Some(action) = self.shortcuts.action(held, key, *sign).map(str::to_owned) {
            self.used = follows;
            let checked = !menus::States::state(&self.runner.action_states(), &action).0;
            self.runner.trigger(&action, checked);
            return;
        }
        if both && types {
            return;
        }
        self.used = follows;
        self.press_key(key, *physical, held, typed);
    }

    fn press_key(&mut self, key: Key, physical: Physical, held: Modifiers, text: &str) {
        let Some(id) = self.active else {
            return;
        };
        if !self.runner.app().accepts_keyboard(id) {
            if !held.intersects(Modifiers::SHIFT | Modifiers::ALT | Modifiers::CONTROL) {
                self.blocked(id);
            }
            return;
        }
        self.on(id, |terminal, at| terminal.pane.key(at, key, physical, held, text));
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
        self.press_key(Key::Character(upper), Physical::default(), Modifiers::NONE, &text);
    }

    /// Passes the terminal with the keyboard on to a screen reader, if there is one.
    pub fn read(&self) {
        let found = self.active.and_then(|id| Some((id, self.panes.get(&id)?)));
        let Some(((id, terminal), input)) = found.zip(self.input).filter(|_| reader::asked()) else {
            return;
        };
        let at = At {
            terminal: id,
            keyboard: true,
            geometry: terminal.place,
            services: self.runner.front(),
        };
        let read = terminal
            .pane
            .read_screen(&at, |term, screen, _| (screen.text().to_owned(), screen.cursor(term)));
        if let Some(screen) = read {
            reader::keep(screen);
            input::read(input);
        }
    }
}

/// The mouse.
impl Terminals {
    /// The terminal at a place of the surface, without its scrollbar.
    fn hit(&self, x: f64, y: f64) -> Option<TerminalId> {
        let inside = |terminal: &Terminal| {
            let (x, y) = terminal.inside(x, y);
            (0.0..terminal.place.width).contains(&x) && (0.0..terminal.place.height).contains(&y)
        };
        let mut shown = self.panes.iter().filter(|(_, terminal)| terminal.shown);
        shown.find(|(_, terminal)| inside(terminal)).map(|(id, _)| *id)
    }

    fn hit_bar(&self, x: f64, y: f64) -> Option<TerminalId> {
        let at_left = self.runner.settings().scroll_bar_position == "left";
        let mut shown = self.panes.iter().filter(|(_, terminal)| terminal.shown);
        shown
            .find(|(_, terminal)| {
                let (left, top, width, height) = terminal.bar(at_left);
                (left..left + width).contains(&x) && (top..top + height).contains(&y)
            })
            .map(|(id, _)| *id)
    }

    fn hit_splitter(&self, x: f64, y: f64) -> Option<(usize, Orientation)> {
        let (layout, _) = self.model.as_ref()?.layout.as_ref()?;
        let near = |start: i32, length: i32, at: f64| {
            (f64::from(start) - REACH..f64::from(start + length) + REACH).contains(&at)
        };
        layout
            .handles
            .iter()
            .enumerate()
            .find(|(_, handle)| near(handle.rect.x, handle.rect.width, x) && near(handle.rect.y, handle.rect.height, y))
            .map(|(index, handle)| (index, handle.orientation))
    }

    fn jump(&mut self, id: TerminalId, y: f64) {
        let Some(terminal) = self.panes.get(&id) else {
            return;
        };
        let size = terminal.state.map_or(1.0, |state| state.scrollbar().1);
        let position = (y - terminal.corner.1) / terminal.place.height.max(1.0) - size / 2.0;
        self.scroll(id, |pane, at| {
            let _ = pane.scroll_to(at, position.clamp(0.0, 1.0));
            None
        });
    }

    fn activate(&mut self, id: TerminalId) {
        if self.active != Some(id) {
            self.runner.update(|app| app.terminal_clicked(id));
            self.runner.update(|app| app.activate_terminal(id));
        }
    }

    pub fn pressed(&mut self, info: &PointerEventInfo) -> bool {
        let button = if info.is_right_button_pressed {
            MouseButton::Right
        } else if info.is_middle_button_pressed {
            MouseButton::Middle
        } else {
            MouseButton::Left
        };
        let (x, y) = (info.x, info.y);
        self.pace.input(Instant::now());
        // What was dragged before may have ended without a word, as when a pen leaves.
        self.let_go();
        if button == MouseButton::Left {
            if let Some((index, orientation)) = self.hit_splitter(x, y) {
                self.paused = true;
                self.drag = Some(Drag::Splitter {
                    index,
                    orientation,
                    from: (x, y),
                });
                return true;
            }
            if let Some(id) = self.hit_bar(x, y) {
                self.drag = Some(Drag::Scrollbar(id));
                self.jump(id, y);
                return true;
            }
        }
        let Some(id) = self.hit(x, y) else {
            return true;
        };
        self.activate(id);
        let held = keys::modifiers(info.modifiers);
        self.drag = Some(Drag::Text(id, button));
        if button == MouseButton::Right && !held.contains(Modifiers::SHIFT) {
            // The menu of Windows opens as the button goes up, with what it shows by then.
            let _ = self.sender.send(Message::TerminalMenu(x, y));
            return false;
        }
        let clicks = self.clicks.add(x, y, button);
        let middle = match self.runner.settings().middle_click_paste.as_str() {
            "none" => None,
            source => Some(source == "selection"),
        };
        self.on(id, |terminal, at| {
            let point = terminal.inside(x, y);
            terminal.pane.press(at, point, Some(button), clicks, held, middle)
        });
        true
    }

    pub fn moved(&mut self, info: &PointerEventInfo) -> bool {
        let (x, y) = (info.x, info.y);
        let before = self.pointer.replace((x, y));
        let held = keys::modifiers(info.modifiers);
        match self.drag {
            Some(Drag::Splitter {
                index,
                orientation,
                from,
            }) => {
                let delta = match orientation {
                    Orientation::Horizontal => x - from.0,
                    Orientation::Vertical => y - from.1,
                };
                // Whole pixels move it; the rest counts for the next time.
                let whole = delta.trunc();
                if whole != 0.0 {
                    let from = match orientation {
                        Orientation::Horizontal => (from.0 + whole, from.1),
                        Orientation::Vertical => (from.0, from.1 + whole),
                    };
                    self.drag = Some(Drag::Splitter {
                        index,
                        orientation,
                        from,
                    });
                    self.runner.update(|app| app.drag_handle(index, whole as i32));
                }
            }
            Some(Drag::Scrollbar(id)) => self.jump(id, y),
            Some(Drag::Text(id, _)) => self.move_over(id, x, y, held),
            None => {
                let id = self.hit(x, y);
                let entered = before.is_none_or(|(x, y)| self.hit(x, y) != id);
                if let Some(id) = id {
                    if entered && self.runner.settings().focus_follows_mouse {
                        self.activate(id);
                    }
                    self.move_over(id, x, y, held);
                }
                let on_bar = |place: Option<(f64, f64)>| place.and_then(|(x, y)| self.hit_bar(x, y));
                if on_bar(before) != on_bar(self.pointer) {
                    self.invalidator.invalidate();
                }
                self.hover(held);
            }
        }
        false
    }

    fn move_over(&mut self, id: TerminalId, x: f64, y: f64, held: Modifiers) {
        self.on(id, |terminal, at| {
            let point = terminal.inside(x, y);
            terminal.pane.motion(at, point, held)
        });
    }

    /// Marks the link under the pointer, and gives the pointer its shape.
    fn hover(&mut self, held: Modifiers) {
        let Some((x, y)) = self.pointer else {
            return;
        };
        let over = self.hit(x, y);
        let settings = self.runner.settings();
        let control = held.contains(Modifiers::CONTROL);
        let (links, files) = (control || settings.underline_links, control || settings.underline_files);
        let mut on_link = false;
        for (id, terminal) in self.panes.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let before = terminal.link;
            if Some(*id) == over {
                let at = At {
                    terminal: *id,
                    keyboard: true,
                    geometry: terminal.place,
                    services: self.runner.front(),
                };
                let point = terminal.inside(x, y);
                if terminal.pane.hover_changed(&at, point, control) {
                    terminal.link = links.then(|| terminal.pane.underline(&at, point, files)).flatten();
                }
                on_link = terminal.link.is_some();
            } else {
                terminal.link = None;
                terminal.pane.forget_hover();
            }
            if terminal.link != before {
                self.invalidator.invalidate();
            }
        }
        let shape = match self.hit_splitter(x, y) {
            Some((_, Orientation::Horizontal)) => InputSystemCursorShape::SizeWestEast,
            Some((_, Orientation::Vertical)) => InputSystemCursorShape::SizeNorthSouth,
            None if on_link => InputSystemCursorShape::Hand,
            None if over.is_some() => InputSystemCursorShape::IBeam,
            None => InputSystemCursorShape::Arrow,
        };
        if shape != self.shape {
            self.shape = shape;
            let _ = self.sender.send(Message::Pointer(shape));
        }
    }

    pub fn left(&mut self, _: &PointerEventInfo) -> bool {
        self.pointer = None;
        for terminal in self.panes.values_mut() {
            terminal.link = None;
            terminal.pane.forget_hover();
        }
        self.invalidator.invalidate();
        false
    }

    pub fn released(&mut self, info: &PointerEventInfo) -> bool {
        let held = keys::modifiers(info.modifiers);
        let (x, y) = (info.x, info.y);
        match self.drag.take() {
            Some(Drag::Splitter { .. }) => {
                self.paused = false;
                self.resize();
            }
            Some(Drag::Text(id, MouseButton::Right)) if !held.contains(Modifiers::SHIFT) => {
                match self.runner.settings().right_click_paste.as_str() {
                    "none" => {}
                    "selection" => self.runner.paste(id, Selection::Primary),
                    _ => self.runner.paste(id, Selection::Clipboard),
                }
                return false;
            }
            Some(Drag::Text(id, button)) => self.on(id, |terminal, at| {
                let point = terminal.inside(x, y);
                // Windows has no primary selection that others could read.
                terminal.pane.release(at, point, Some(button), held, false)
            }),
            Some(Drag::Scrollbar(_)) | None => {}
        }
        self.invalidator.invalidate();
        true
    }

    /// The mouse was taken away, as by another program.
    pub fn let_go(&mut self) {
        if self.drag.take().is_some() && std::mem::take(&mut self.paused) {
            self.resize();
        }
    }

    pub fn turned(&mut self, info: &PointerEventInfo) -> bool {
        // A notch of Windows is 120, as in the core.
        let angle = info.wheel_delta * WHEEL_NOTCH as i32 / 120;
        let (x, y) = (info.x, info.y);
        let Some(id) = self.hit(x, y).or_else(|| self.hit_bar(x, y)) else {
            return true;
        };
        if info.is_horizontal_mouse_wheel {
            return true;
        }
        self.pace.input(Instant::now());
        let settings = self.runner.settings();
        let (zooms, alternate) = (settings.wheel_zoom, settings.alternate_scrolling);
        if zooms && keys::modifiers(info.modifiers).contains(Modifiers::CONTROL) {
            let steps = self.panes.get_mut(&id).map_or(0, |terminal| {
                let place = terminal.place;
                terminal.pane.wheel_zoom(&place, (angle, 0))
            });
            if steps != 0 {
                self.runner.update(|app| app.zoom_terminal(id, steps));
            }
            return true;
        }
        self.on(id, |terminal, at| {
            let point = terminal.inside(x, y);
            terminal.pane.wheel(at, (angle, 0), point, alternate)
        });
        true
    }
}
