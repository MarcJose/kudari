// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The terminals of the tab in front, all on one surface of an interface in plain Rust: where each
//! of them stands, its frames, the keys, the mouse, the search, and what changes with the time.
//! The interface gives a [`Toolkit`], tells the surface what happens, and shows what it gives
//! back: the frames of the terminals with [`Surface::frame`], the [`Shape`]s over them, and the
//! [`Pointer`].
//!
//! After each call, the interface asks [`Surface::take_redraw`] whether a frame is due, and
//! [`Surface::next`] when to call [`Surface::tick`].

mod carry;
mod input;
mod mouse;
mod shapes;

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::vte::ansi::Rgb;

use crate::app::{self, Model};
use crate::badge::Letters;
use crate::canvas::Glyphs;
use crate::colors;
use crate::fonts::{Cell, Fonts, Source};
use crate::frames::Look;
use crate::options::Options;
use crate::pacing::{Blink, Pace};
use crate::pane::{At, Geometry, HintFiles, Pane, Scrolled, Search, State, Underline};
use crate::quads::Quads;
use crate::reader::{Reading, Say, Speech};
use crate::render::Rect;
use crate::runner::{Front, Runner};
use crate::screen::{Screen, Sheet, Shown};
use crate::services::{Selection, Themes};
use crate::sessions::TerminalId;
use crate::settings::Settings;
use crate::shortcuts::Shortcuts;
use crate::terminal;
use crate::view::Effect;

pub use mouse::{Motion, Pointer, Wheel};
pub use shapes::Shape;

/// How long the new size of a terminal shows.
const SIZE: Duration = Duration::from_secs(1);
/// How long the lines that scrolled in are marked.
const MARK: Duration = Duration::from_millis(250);
/// How long after output the places of the matches are found again: not for each line of it.
const MATCHES: Duration = Duration::from_millis(250);
/// How long the pointer rests on a link before its address shows.
const ADDRESS: Duration = Duration::from_millis(300);
/// Between the lines that a selection scrolls by beyond the edge of its terminal.
const ROLL: Duration = Duration::from_millis(60);
/// Between the frames while the history scrolls on by itself.
const GLIDE: Duration = Duration::from_millis(16);

/// What a surface needs of an interface besides its [`Front`]: above all its fonts.
pub trait Toolkit: Front {
    /// What the fonts of a terminal are made from. Another one needs other fonts.
    type Choice: Clone + PartialEq;
    /// The fonts themselves, which find the glyphs and draw them.
    type Fonts: Source + Letters;
    /// What the frames of a terminal are kept in: [`crate::quads::Quads`], or one of the toolkit.
    type Sheet: Sheet<Self::Fonts>;

    /// The fonts that the settings ask for, `zoom` points larger.
    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Self::Choice;

    /// The fonts for a choice. Each terminal asks once, and again when its choice changes or its
    /// frames were freed.
    fn fonts(&self, choice: &Self::Choice) -> Self::Fonts;

    /// The size of a cell with `spacing` pixels more between the lines, at `ratio` pixels of the
    /// device for each of the interface.
    fn cell(&self, choice: &Self::Choice, spacing: i32, ratio: f64) -> Cell;

    /// How wide and high `text` is, for what the surface writes over a terminal.
    fn text_size(&self, choice: &Self::Choice, text: &str) -> (f64, f64);

    /// Gives what brings the files of the link numbers from another thread to
    /// [`Surface::hint_files`] on that of the interface.
    fn hint_files(&self) -> impl FnOnce(TerminalId, HintFiles) + Send + 'static;

    /// How soon a click follows another one to count as a double click.
    fn double_click(&self) -> Duration {
        Duration::from_millis(400)
    }

    /// How long a cursor that blinks shows, and then hides; zero where the user wants no blinking.
    fn blink(&self) -> Duration {
        Duration::from_millis(500)
    }

    /// How far the mouse moves with selected text before it carries that away.
    fn drag_distance(&self) -> f64 {
        8.0
    }

    /// How thick the handle of a scrollbar is, and how thick under the pointer.
    fn scrollbar(&self) -> (f64, f64) {
        (2.0, 6.0)
    }
}

/// A terminal as it shows.
struct Terminal<T: Toolkit> {
    pane: Pane,
    screen: Screen<T::Sheet>,
    glyphs: Glyphs<T::Fonts>,
    choice: T::Choice,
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
    /// The address of that link, where its text says something else.
    address: Option<Address>,
    /// The places that the user marked on the scrollbar, from 0 to 1.
    markers: Vec<f64>,
    state: Option<State>,
    /// The lines that scrolled in, marked until then.
    mark: Option<(Scrolled, Instant)>,
    /// Where the matches of a search lie in the history, from 0 to 1.
    matches: Vec<f64>,
    /// When they are found again, after output.
    stale: Option<Instant>,
}

impl<T: Toolkit> Terminal<T> {
    fn new(choice: T::Choice, fonts: T::Fonts, cell: Cell) -> Self {
        Self {
            pane: Pane::default(),
            screen: Screen::default(),
            glyphs: Glyphs::new(Fonts::new(fonts)),
            choice,
            cell,
            place: Geometry::default(),
            corner: (0.0, 0.0),
            shown: false,
            size: None,
            hints: false,
            link: None,
            address: None,
            markers: Vec::new(),
            state: None,
            mark: None,
            matches: Vec::new(),
            stale: None,
        }
    }

    /// A place of the surface from the corner of the text.
    fn inside(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x - self.corner.0, y - self.corner.1)
    }
}

/// The address of a link that a program gave another text.
struct Address {
    text: String,
    /// When it shows, until it does.
    due: Option<Instant>,
}

/// A terminal that lights up, as for a bell.
struct Flash {
    terminal: TerminalId,
    color: Rgb,
    alpha: f64,
    /// Nothing for one that stays.
    until: Option<Instant>,
}

/// The frame of a terminal, to show.
pub struct Drawn<'a, P = Quads> {
    pub terminal: TerminalId,
    /// What it shows; nothing where the frame cannot be shown, and then what the interface has of
    /// the last one, as buffers on the graphics card, has to go as well.
    pub sheet: Option<&'a mut P>,
    /// Whether all of it was drawn, and not only lines that changed. Only then the badge may be
    /// another one.
    pub whole: bool,
    /// The sides of the text, and its corner on the surface.
    pub place: Geometry,
    pub corner: (f64, f64),
}

/// Where a search goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The pattern is being typed.
    Typed,
    Forwards,
    Backwards,
}

/// It lives on the thread of the interface, with the runner of the app.
pub struct Surface<T: Toolkit> {
    pub runner: Runner<T>,
    model: Option<Model>,
    terminals: BTreeMap<TerminalId, Terminal<T>>,
    active: Option<TerminalId>,
    shortcuts: Shortcuts,
    options: Options,
    /// The sides of the surface and the pixels of the device for each of its own.
    sides: (f64, f64, f64),
    /// A window of Kudari has the keyboard.
    foreground: bool,
    /// The active terminal has it, and not the search or another window.
    focused: bool,
    /// Why the programs keep their size for now: an edge of the window or a splitter is dragged,
    /// and each change would draw the prompt anew.
    edge: bool,
    splitter: bool,
    redraw: bool,
    preedit: String,
    clicks: mouse::Clicks,
    drag: Option<mouse::Drag>,
    pointer: Option<(f64, f64)>,
    shape: Pointer,
    /// The color that the word under the pointer names.
    swatch: Option<Rgb>,
    /// When a selection scrolls on, as the pointer is beyond the edge of its terminal.
    roll: Option<Instant>,
    /// The history of a terminal that scrolls on after a touchpad.
    glide: Option<mouse::Glide>,
    /// Since when the window is hidden, with whether its frames are gone.
    hidden: Option<(Instant, bool)>,
    /// The selected text that the mouse carries away, until the interface takes it.
    carried: Option<String>,
    flash: Option<Flash>,
    /// The sizes of the terminals show until then.
    resized: Option<Instant>,
    blink: Blink,
    pace: Pace,
    /// When output that had to wait gets its frame.
    due: Option<Instant>,
    speech: Speech,
}

impl<T: Toolkit> Surface<T> {
    /// The terminals of the app in `runner`, before the interface shows them.
    pub fn new(runner: Runner<T>) -> Self {
        let shortcuts = Shortcuts::load(runner.front().store());
        Self {
            runner,
            model: None,
            terminals: BTreeMap::new(),
            active: None,
            shortcuts,
            options: terminal::options().unwrap_or_default(),
            sides: (0.0, 0.0, 1.0),
            foreground: true,
            focused: true,
            edge: false,
            splitter: false,
            redraw: false,
            preedit: String::new(),
            clicks: mouse::Clicks::default(),
            drag: None,
            pointer: None,
            shape: Pointer::Arrow,
            swatch: None,
            roll: None,
            glide: None,
            hidden: None,
            carried: None,
            flash: None,
            resized: None,
            blink: Blink::new(Instant::now()),
            pace: Pace::default(),
            due: None,
            speech: Speech::default(),
        }
    }

    /// The tabs and terminals as [`Self::arrange`] had them last.
    pub fn model(&self) -> Option<&Model> {
        self.model.as_ref()
    }

    /// The terminal with the keyboard.
    pub fn active(&self) -> Option<TerminalId> {
        self.active
    }

    /// Why the program of the active terminal did not start, if it did not.
    pub fn failed(&self) -> Option<&str> {
        let mut failed = self.model.as_ref()?.failed_starts.iter();
        let (_, reason) = failed.find(|(terminal, _)| Some(*terminal) == self.active)?;
        Some(reason)
    }

    /// Whether the surface has to be drawn again.
    pub fn redraw(&self) -> bool {
        self.redraw
    }

    /// Whether the surface has to be drawn again, which the caller does now.
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// The width and the height of the surface, in pixels of the interface, of which each has
    /// `ratio` of the device.
    pub fn set_sides(&mut self, width: f64, height: f64, ratio: f64) {
        let sides = (width, height, ratio);
        if self.sides != sides {
            self.sides = sides;
            self.fit();
        }
    }

    /// The settings changed, after an [`crate::app::Effect::PublishSettings`].
    pub fn apply_settings(&mut self) {
        self.options = terminal::options().unwrap_or_default();
        self.shortcuts = Shortcuts::load(self.runner.front().store());
        self.fit();
    }

    /// Gives the app the size of the surface, and then the terminals theirs: with another font,
    /// also where the app has nothing to change.
    fn fit(&mut self) {
        let (width, height, ratio) = self.sides;
        if width > 0.0 {
            let (settings, front) = (self.runner.settings(), self.runner.front());
            let choice = front.choice(settings, &self.options, 0);
            let cell = front.cell(&choice, settings.line_spacing, ratio);
            self.runner
                .set_geometry(width as i32, height as i32, cell.width, cell.height);
            self.arrange();
        }
    }

    /// Whether the scrollbars stand left of the text.
    fn bars_left(&self) -> bool {
        self.runner.settings().scroll_bar_position == "left"
    }

    /// Brings the terminals in line with the tab in front, after an
    /// [`crate::app::Effect::Publish`].
    pub fn arrange(&mut self) {
        let model = self.runner.model();
        self.terminals.retain(|terminal, _| model.terminals.contains(terminal));
        for terminal in self.terminals.values_mut() {
            terminal.shown = false;
        }
        self.active = model.layout.as_ref().map(|(_, active)| *active);
        let ratio = self.sides.2;
        let bar = terminal::scrollbar_space();
        let left = if self.bars_left() { bar } else { 0.0 };
        let (settings, front) = (self.runner.settings(), self.runner.front());
        for (id, rect) in model.layout.iter().flat_map(|(layout, _)| &layout.terminals) {
            let zoom = model.font_zoom.iter().find(|(terminal, _)| terminal == id);
            let choice = front.choice(settings, &self.options, zoom.map_or(0, |(_, zoom)| *zoom));
            let cell = front.cell(&choice, settings.line_spacing, ratio);
            let terminal = self
                .terminals
                .entry(*id)
                .or_insert_with(|| Terminal::new(choice.clone(), front.fonts(&choice), cell));
            if terminal.choice != choice {
                terminal.glyphs = Glyphs::new(Fonts::new(front.fonts(&choice)));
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
        self.model = Some(model);
        self.resize();
        self.redraw = true;
    }

    /// An edge of the window is being dragged, or no longer: until then, the programs keep their
    /// size.
    pub fn drag_edge(&mut self, dragged: bool) {
        self.edge = dragged;
        self.resize();
    }

    /// Gives the programs the size of their terminals.
    fn resize(&mut self) {
        if self.edge || self.splitter || self.sides.0 <= 0.0 {
            return;
        }
        let mut changed = false;
        for (id, terminal) in self.terminals.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let place = &terminal.place;
            if place.width <= place.cell_width || place.height <= place.cell_height {
                continue;
            }
            let size = place.grid();
            if terminal.size != Some(size)
                && let Some(backend) = terminal::backend(*id)
            {
                backend.resize(size.0, size.1, place.cell_width as u16, place.cell_height as u16);
                changed |= terminal.size.replace(size).is_some();
            }
        }
        if changed && self.runner.settings().show_size_hint {
            self.resized = Some(Instant::now() + SIZE);
            self.redraw = true;
        }
    }

    /// Runs `action` on a terminal and carries out what it leaves to the interface.
    fn on(&mut self, id: TerminalId, action: impl FnOnce(&mut Terminal<T>, &At) -> Vec<Effect>) {
        let Some(terminal) = self.terminals.get_mut(&id) else {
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
    fn carry_out(&mut self, id: TerminalId, left: Vec<Effect>) {
        for effect in left {
            match effect {
                Effect::Paste { selection: true } => self.runner.paste(id, Selection::Primary),
                Effect::Paste { selection: false } => self.runner.paste(id, Selection::Clipboard),
                Effect::Scroll(lines) => {
                    self.scroll(id, |pane, at| pane.scroll(at, lines));
                }
                Effect::Hints(shown) => self.show_hints(id, shown),
                Effect::SelectionMode(_) | Effect::Refresh | Effect::Repaint => self.redraw = true,
                // The pane did these.
                Effect::Type(_)
                | Effect::Write(_)
                | Effect::OpenLink(_)
                | Effect::OpenLook(_)
                | Effect::Copy(_)
                | Effect::CopyPrimary(_) => {}
            }
        }
    }

    /// Runs `action` where it leaves nothing to the interface, and shows what it changed.
    fn act<R: Default>(&mut self, id: TerminalId, action: impl FnOnce(&mut Pane, &At) -> R) -> R {
        let mut result = R::default();
        self.on(id, |terminal, at| {
            result = action(&mut terminal.pane, at);
            vec![Effect::Repaint]
        });
        result
    }

    fn show_hints(&mut self, id: TerminalId, shown: bool) {
        if let Some(terminal) = self.terminals.get_mut(&id)
            && terminal.hints != shown
        {
            terminal.hints = shown;
            self.redraw = true;
        }
    }

    /// Gives whether anything moved.
    fn scroll(&mut self, id: TerminalId, action: impl FnOnce(&mut Pane, &At) -> Option<Scrolled>) -> bool {
        let scrolled = self.act(id, action);
        let moved = scrolled.is_some();
        if let Some(scrolled) = scrolled.filter(|_| self.runner.settings().highlight_scrolled_lines)
            && let Some(terminal) = self.terminals.get_mut(&id)
        {
            terminal.mark = Some((scrolled, Instant::now() + MARK));
        }
        moved
    }

    /// Does an effect of the app as far as it concerns the terminals, and gives it back where the
    /// interface has something to do for it as well.
    pub fn show(&mut self, effect: app::Effect) -> Option<app::Effect> {
        match &effect {
            app::Effect::Publish | app::Effect::UpdateActions | app::Effect::Focus(_) => self.arrange(),
            app::Effect::PublishSettings => self.apply_settings(),
            app::Effect::Repaint(id) => {
                self.output(*id);
                return None;
            }
            app::Effect::Highlight { terminal, persistent } => {
                self.highlight(*terminal, *persistent);
                return None;
            }
            app::Effect::RemoveHighlight => {
                self.remove_highlight();
                return None;
            }
            app::Effect::TerminalAction { terminal, action } if self.action(*terminal, action) => return None,
            _ => {}
        }
        Some(effect)
    }

    /// Does an [`crate::app::Effect::TerminalAction`]. False for one that takes the interface, as
    /// its search bar.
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
    /// lies near counts, and nothing means that a search backwards decides.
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

    /// Finds the places of the matches for the scrollbar.
    fn find_matches(&mut self, id: TerminalId) {
        let Some(terminal) = self.terminals.get_mut(&id) else {
            return;
        };
        let rows = terminal.place.height.max(1.0) as usize;
        let at = At {
            terminal: id,
            keyboard: true,
            geometry: terminal.place,
            services: self.runner.front(),
        };
        terminal.stale = None;
        terminal.matches = terminal.pane.search_lines(&at, rows).unwrap_or_default();
    }

    /// The search bar closed.
    pub fn end_search(&mut self, id: TerminalId) {
        self.act(id, Pane::end_search);
        if let Some(terminal) = self.terminals.get_mut(&id) {
            terminal.matches.clear();
            terminal.stale = None;
        }
    }

    /// Files for the numbers of the links, as [`Toolkit::hint_files`] brings them.
    pub fn hint_files(&mut self, id: TerminalId, found: HintFiles) {
        self.act(id, |pane, _| pane.hint_files(found));
    }

    /// Whether a screen reader listens. Without one, nothing is read.
    pub fn listen(&mut self, listens: bool) {
        self.speech.listen(listens);
        self.redraw = true;
    }

    /// Whether a screen reader wants to hear what happens in the terminals.
    pub fn listens(&self) -> bool {
        self.speech.listens()
    }

    /// Does something with a terminal that a screen reader reads.
    fn read<R>(&self, id: TerminalId, action: impl FnOnce(&Pane, &At) -> Option<R>) -> Option<R> {
        let terminal = self.terminals.get(&id)?;
        let at = At {
            terminal: id,
            keyboard: self.active == Some(id),
            geometry: terminal.place,
            services: self.runner.front(),
        };
        action(&terminal.pane, &at)
    }

    /// The text on the screen of the active terminal and the offset of its cursor, in UTF-16 units,
    /// for screen readers that count in them.
    pub fn screen_text(&self) -> Option<(String, Option<usize>)> {
        self.read(self.active?, |pane, at| {
            pane.read_screen(at, |term, screen, _| (screen.text().to_owned(), screen.cursor(term)))
        })
    }

    /// The text of a terminal for screen readers.
    pub fn reading(&self, id: TerminalId) -> Option<Reading> {
        let reading = self.read(id, |pane, at| {
            pane.read_screen(at, |term, screen, _| {
                let (columns, lines) = (term.columns(), term.screen_lines());
                let place = at.geometry.origin(columns, lines);
                let reading = Reading::new(screen, screen.cursor(term), screen.selection(term));
                let reading = Reading {
                    typed: pane.typed(),
                    ..reading.up_to(term.grid().cursor.point.column.0)
                };
                (reading, place, (columns as f64, lines as f64))
            })
        });
        let ((reading, (x, y), (columns, lines)), terminal) = reading.zip(self.terminals.get(&id))?;
        let (width, height) = (terminal.place.cell_width, terminal.place.cell_height);
        Some(Reading {
            corner: (terminal.corner.0 + x, terminal.corner.1 + y),
            cell: (width, height),
            size: (columns * width, lines * height),
            ..reading
        })
    }

    /// Where a terminal lies on the surface.
    pub fn area(&self, id: TerminalId) -> Option<Rect> {
        let terminal = self.terminals.get(&id)?;
        Some(Rect {
            x: terminal.corner.0,
            y: terminal.corner.1,
            width: terminal.place.width,
            height: terminal.place.height,
        })
    }

    /// The terminals of the tab in front.
    pub fn shown(&self) -> impl Iterator<Item = TerminalId> {
        let terminals = self.terminals.iter();
        terminals.filter(|(_, terminal)| terminal.shown).map(|(id, _)| *id)
    }

    /// The output that a screen reader says now, of the terminal with the keyboard. To ask with
    /// each frame, as [`Self::next`] counts on it.
    pub fn heard(&mut self, now: Instant) -> Option<String> {
        let listened = self.active.filter(|_| self.foreground && self.focused);
        let (id, restart) = match self.speech.say(listened, now) {
            Say::Nothing => return None,
            Say::FromNow(id) => (id, true),
            Say::Output(id) => (id, false),
        };
        self.read(id, |pane, at| pane.new_output(at, restart))
            .filter(|output| !output.is_empty())
    }
}

/// The drawing.
impl<T: Toolkit> Surface<T> {
    /// Draws the terminals in front and hands each to `take`, with textures of at most `most`
    /// pixels a side.
    pub fn frame(&mut self, most: u32, mut take: impl FnMut(Drawn<T::Sheet>)) {
        self.redraw = false;
        let now = Instant::now();
        let settings = self.runner.settings();
        let (opaque, bold_intense) = (settings.opacity >= 100, settings.bold_intense);
        let scheme = colors::active();
        let (hides, fade, _) = self.blinking(now);
        for (id, terminal) in self.terminals.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let Some(backend) = terminal::backend(*id) else {
                continue;
            };
            self.runner.painted(*id);
            let active = self.active == Some(*id);
            let badge = self.options.badge.as_ref().map(|badge| backend.badge(&badge.format));
            let state = State::of(&backend.lock());
            if active && terminal.state.is_none_or(|before| before.cursor != state.cursor) {
                self.blink.wake(now);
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
                cursor_fade: if active { fade } else { 1.0 },
                hints: terminal.hints,
                opaque,
                most,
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
                let (id, deliver) = (*id, self.runner.front().hint_files());
                let at = At {
                    terminal: id,
                    keyboard: true,
                    geometry: terminal.place,
                    services: self.runner.front(),
                };
                terminal
                    .pane
                    .look_for_hint_files(&at, words, move |files| deliver(id, files));
            }
            take(Drawn {
                terminal: *id,
                sheet: outcome.ready.then(|| terminal.screen.sheet()),
                whole: outcome.whole,
                place: terminal.place,
                corner: terminal.corner,
            });
        }
    }

    /// The graphics card lost what it had, or another one draws: the next frames are whole.
    pub fn forget(&mut self) {
        for terminal in self.terminals.values_mut() {
            terminal.screen.forget();
        }
        self.redraw = true;
    }

    /// The periodic look of [`Runner::poll`]. Gives whether the interface has to free the frames that
    /// it has and what it draws them with, as the window has been hidden for as long as the
    /// settings say. The next frames are whole.
    pub fn poll(&mut self, now: Instant) -> bool {
        self.runner.poll();
        if self.runner.app().window_visible() {
            self.hidden = None;
            return false;
        }
        let after = u64::try_from(self.runner.settings().release_graphics_after).unwrap_or(0);
        let (since, gone) = self.hidden.get_or_insert((now, false));
        if *gone || after == 0 || now.saturating_duration_since(*since) < Duration::from_secs(after) {
            return false;
        }
        *gone = true;
        let front = self.runner.front();
        for terminal in self.terminals.values_mut() {
            terminal.screen = Screen::default();
            terminal.glyphs = Glyphs::new(Fonts::new(front.fonts(&terminal.choice)));
        }
        self.redraw = true;
        true
    }
}

/// What changes with the time.
impl<T: Toolkit> Surface<T> {
    /// A terminal asks for a frame after output, with an [`crate::app::Effect::Repaint`].
    pub fn output(&mut self, id: TerminalId) {
        let now = Instant::now();
        self.speech.output(id, now);
        if let Some(terminal) = self.terminals.get_mut(&id)
            && terminal.pane.searches()
        {
            terminal.stale.get_or_insert(now + MATCHES);
        }
        match self.pace.wait(now, self.runner.settings().output_frame_rate) {
            None => self.redraw = true,
            Some(wait) => self.due = Some(now + wait),
        }
    }

    /// Does an [`crate::app::Effect::Highlight`].
    pub fn highlight(&mut self, terminal: TerminalId, persistent: bool) {
        let settings = self.runner.settings();
        let (time, alpha) = (
            settings.terminal_highlight_duration,
            settings.terminal_highlight_opacity,
        );
        let accent = self.accent();
        self.light_up(terminal, accent, alpha, (!persistent).then_some(time));
    }

    /// Does an [`crate::app::Effect::RemoveHighlight`].
    pub fn remove_highlight(&mut self) {
        self.flash = None;
        self.redraw = true;
    }

    /// Shows that the keyboard of a terminal is locked.
    fn blocked(&mut self, terminal: TerminalId) {
        let settings = self.runner.settings();
        let color = setting_color(&settings.keyboard_block_color, colors::active().foreground);
        let (time, alpha) = (settings.keyboard_block_duration, settings.keyboard_block_opacity);
        self.light_up(terminal, color, alpha, Some(time));
    }

    /// Lights a terminal up for `time` milliseconds, or until it has to stop.
    fn light_up(&mut self, terminal: TerminalId, color: Rgb, alpha: f64, time: Option<i32>) {
        let time = time.map(|time| Duration::from_millis(u64::try_from(time).unwrap_or(0)));
        if time.is_some_and(|time| time.is_zero()) {
            return;
        }
        self.flash = Some(Flash {
            terminal,
            color,
            alpha,
            until: time.map(|time| Instant::now() + time),
        });
        self.redraw = true;
    }

    /// The accent color of the desktop, or that of the text.
    fn accent(&self) -> Rgb {
        let ink = colors::active().foreground;
        let palette = Themes::palette(self.runner.front(), None);
        palette.map_or(ink, |palette| setting_color(&palette.highlight, ink))
    }

    /// Whether the cursor hides now, how far it shows, and how long that stays so.
    fn blinking(&self, now: Instant) -> (bool, f64, Option<Duration>) {
        let state = self
            .active
            .and_then(|id| self.terminals.get(&id))
            .and_then(|terminal| terminal.state);
        let blinks = state.is_some_and(|state| state.blinks);
        if !blinks || !self.foreground || !self.runner.app().window_visible() {
            return (false, 1.0, None);
        }
        let rest = u64::try_from(self.runner.settings().cursor_blink_timeout).unwrap_or(0);
        let (half, rest) = (self.runner.front().blink(), Duration::from_secs(rest));
        if self.runner.settings().animated_cursor {
            let (fade, next) = self.blink.fades(now, half, rest);
            return (false, fade, next);
        }
        let (hides, next) = self.blink.hides(now, half, rest);
        (hides, 1.0, next)
    }

    fn addresses(&self) -> impl Iterator<Item = &Address> {
        self.terminals.values().filter_map(|terminal| terminal.address.as_ref())
    }

    /// When something changes without anyone doing something, if it does.
    pub fn next(&self, now: Instant) -> Option<Instant> {
        let marks = self.terminals.values().filter_map(|terminal| terminal.mark.as_ref());
        marks
            .map(|(_, until)| *until)
            .chain(self.terminals.values().filter_map(|terminal| terminal.stale))
            .chain(self.blinking(now).2.map(|wait| now + wait))
            .chain(self.addresses().filter_map(|address| address.due))
            .chain(self.roll)
            .chain(self.glide.as_ref().map(|glide| glide.last + GLIDE))
            .chain(self.flash.as_ref().and_then(|flash| flash.until))
            .chain(self.resized)
            .chain(self.due)
            .chain(self.speech.due())
            .min()
    }

    /// The time of [`Self::next`] came.
    pub fn tick(&mut self, now: Instant) {
        for terminal in self.terminals.values_mut() {
            terminal.mark = terminal.mark.take().filter(|(_, until)| *until > now);
            if let Some(address) = &mut terminal.address {
                address.due = address.due.filter(|due| *due > now);
            }
        }
        let stale = |(id, terminal): (&TerminalId, &Terminal<T>)| terminal.stale.filter(|due| *due <= now).map(|_| *id);
        let stale: Vec<_> = self.terminals.iter().filter_map(stale).collect();
        for id in stale {
            self.find_matches(id);
        }
        self.flash = self
            .flash
            .take()
            .filter(|flash| flash.until.is_none_or(|until| until > now));
        self.resized = self.resized.filter(|until| *until > now);
        self.due = self.due.filter(|due| *due > now);
        if self.roll.is_some_and(|due| due <= now) {
            self.roll(now);
        }
        self.glide(now);
        self.redraw = true;
    }
}

/// A color of the settings, else `fallback`.
fn setting_color(text: &str, fallback: Rgb) -> Rgb {
    colors::parse_color(text).unwrap_or(fallback)
}
