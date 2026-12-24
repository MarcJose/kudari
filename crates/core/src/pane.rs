// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! A terminal as the interface shows it: what keys, input methods, the mouse and the wheel do in
//! it, its search, links and link numbers, and its text for screen readers, in the pixels of the
//! interface. The [`View`] works in cells; the pane finds the cells, locks the terminal for it,
//! and carries out what needs nothing but the terminal and the [`Services`] of the platform. The
//! interface draws, and shows the rest.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler};

use crate::file_looks;
use crate::input::{Key, Modifiers, MouseButton};
use crate::new_output::NewOutput;
use crate::render;
use crate::screen_text::ScreenText;
use crate::services::{Selection, Services};
use crate::sessions::TerminalId;
use crate::terminal::{self, Backend, Proxy};
use crate::view::{self, Context, Effect, Found, HintWord, Link, Look, Physical, View};

/// The place of a pane in the interface and the size of its cells, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub width: f64,
    pub height: f64,
    pub cell_width: f64,
    pub cell_height: f64,
    /// Pixels of the device for each pixel of the interface.
    pub pixel_ratio: f64,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            cell_width: 1.0,
            cell_height: 1.0,
            pixel_ratio: 1.0,
        }
    }
}

impl Geometry {
    /// The top left corner of a grid of `columns` and `lines`, on a pixel of the device: with
    /// cells of whole pixels, every cell then starts on one, and lines are as wide in each.
    #[must_use]
    pub fn origin(&self, columns: usize, lines: usize) -> (f64, f64) {
        let (x, y) = terminal::text_origin(
            self.width,
            self.height,
            columns as f64 * self.cell_width,
            lines as f64 * self.cell_height,
        );
        let ratio = self.pixel_ratio.max(0.25);
        ((x * ratio).round() / ratio, (y * ratio).round() / ratio)
    }

    /// The columns and lines that fit. The pane leaves out the scrollbar, which
    /// [`terminal::grid_size`] counts in.
    #[must_use]
    pub fn grid(&self) -> (u16, u16) {
        terminal::grid_size(
            (self.width + terminal::scrollbar_space()) as i32,
            self.height as i32,
            self.cell_width,
            self.cell_height,
        )
    }

    /// The cell at `x`, `y`, and the side within it. It has to come from the same lock of
    /// `term` as what reads the cell: in between, the program can switch to the alternate
    /// screen or clear the scrollback, and the point would be off the grid.
    pub fn cell<T>(&self, term: &Term<T>, x: f64, y: f64) -> (Point, Side) {
        let (columns, lines) = (term.columns(), term.screen_lines());
        let (origin_x, origin_y) = terminal::text_origin(
            self.width,
            self.height,
            columns as f64 * self.cell_width,
            lines as f64 * self.cell_height,
        );
        let (x, y) = (x - origin_x, y - origin_y);
        let column = ((x / self.cell_width).floor().max(0.0) as usize).min(columns - 1);
        let line = ((y / self.cell_height).floor().max(0.0) as i32).min(lines as i32 - 1);
        let side = if x / self.cell_width - (column as f64) < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let offset = term.grid().display_offset() as i32;
        (Point::new(Line(line - offset), Column(column)), side)
    }
}

/// Where an input goes: the terminal, whether its keyboard is open, the place of the pane and
/// the platform.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub terminal: TerminalId,
    /// False while the user locked the keyboard of the terminal: the program then sees
    /// neither keys nor the mouse.
    pub keyboard: bool,
    pub geometry: Geometry,
    pub services: &'a dyn Services,
}

/// The lines that came into view by scrolling, in pixels of the pane, to mark them for a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrolled {
    pub y: f64,
    pub height: f64,
}

/// What an interface shows of a terminal besides its text: the scrollbar, the place of the cursor
/// for input methods, and whether the cursor blinks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub history: usize,
    pub lines: usize,
    /// How many lines the view is scrolled back.
    pub offset: usize,
    pub cursor: Point,
    /// Blinking and fading would only redraw the same frame while the cursor is hidden by
    /// the program or below the screen, many times a second for the fading one.
    pub blinks: bool,
    pub selection_mode: bool,
}

impl State {
    #[must_use]
    pub fn of<T: EventListener>(term: &Term<T>) -> Self {
        Self {
            history: term.grid().history_size(),
            lines: term.screen_lines(),
            offset: term.grid().display_offset(),
            cursor: term.grid().cursor.point,
            blinks: term.cursor_style().blinking && render::cursor_on_screen(term),
            selection_mode: view::selection_mode(term),
        }
    }

    /// Where the handle of the scrollbar starts and how long it is, each from 0 to 1.
    #[must_use]
    pub fn scrollbar(&self) -> (f64, f64) {
        let total = (self.history + self.lines).max(1) as f64;
        (
            self.history.saturating_sub(self.offset) as f64 / total,
            self.lines as f64 / total,
        )
    }

    /// The line of the cursor on the screen. One below it, while the view is scrolled back,
    /// keeps input methods at the last line.
    #[must_use]
    pub fn cursor_line(&self) -> usize {
        let line = self.cursor.line.0 + self.offset as i32;
        usize::try_from(line).unwrap_or(0).min(self.lines.saturating_sub(1))
    }
}

/// How a search looks for its pattern.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub case_sensitive: bool,
    pub regular_expression: bool,
    /// The search stays, and the interface shows all its matches.
    pub highlight_all: bool,
}

/// The line under a link, in pixels of the pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Underline {
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

/// The files that a look found among the words of the link numbers; see
/// [`Pane::look_for_hint_files`].
pub struct HintFiles {
    generation: u64,
    links: Vec<(String, i32, i32)>,
}

/// How long the files among the words of the link numbers may take to look up.
const HINT_FILES_TIME: Duration = Duration::from_millis(100);

/// Lines above the screen that a search while typing reads: the whole history would take each
/// key long in a long one.
const NEAR: usize = 1000;

/// What the pointer was over last; see [`Pane::hover_changed`].
#[derive(Clone, Copy, PartialEq, Eq)]
struct Hover {
    line: i32,
    column: usize,
    scrolled: usize,
    columns: usize,
    lines: usize,
    control: bool,
    changes: u64,
}

/// What the text for screen readers was made from: the count of changes of the text, the
/// scroll of the view and the size of the screen.
type ScreenKey = (u64, usize, usize, usize);

/// The state of a pane besides its terminal.
#[derive(Default)]
pub struct Pane {
    view: View,
    /// Where the left button went down, to tell a click from a selection.
    press: Option<(f64, f64)>,
    /// Whether the user typed since [`Pane::take_typed`], whose echo a screen reader says itself.
    typed: Cell<bool>,
    /// What the pointer was over last.
    hover: Cell<Option<Hover>>,
    /// The text of the screen for screen readers and what it was made from, made when a screen
    /// reader asks and kept until the text or the view changes.
    screen: RefCell<Option<(ScreenKey, ScreenText)>>,
    /// Counts the texts made for screen readers.
    screens: Cell<u64>,
    /// Where the cursor was when screen readers were told of output last.
    new_output: RefCell<NewOutput>,
    /// Whether the link numbers show.
    hints_shown: bool,
    /// The words on the screen that the link numbers were found in.
    hint_words: Vec<HintWord>,
    /// Counts the looks for files among them, so that an old one is dropped.
    hint_generation: u64,
    /// A thread looks for files; on a drive that hangs it may never come back.
    hint_looking: Arc<AtomicBool>,
}

impl Pane {
    #[must_use]
    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn view_mut(&mut self) -> &mut View {
        &mut self.view
    }

    /// Whether the user typed since [`Pane::take_typed`].
    pub fn typed(&self) -> bool {
        self.typed.get()
    }

    /// Whether the user typed since the last call.
    pub fn take_typed(&self) -> bool {
        self.typed.replace(false)
    }

    /// Runs `action` on the view with the locked terminal, then carries out its effects and
    /// returns what is left for the interface.
    fn handle(
        &mut self,
        at: &At,
        action: impl FnOnce(&mut View, &mut Term<Proxy>, &Context) -> Vec<Effect>,
    ) -> Vec<Effect> {
        let Some(backend) = terminal::backend(at.terminal) else {
            return Vec::new();
        };
        let options = terminal::options().unwrap_or_default();
        let directory = || backend.working_directory();
        // With its keyboard locked, the program sees the mouse no more than the keys.
        let context = Context {
            options: &options,
            tracks_mouse: backend.tracks_mouse() && at.keyboard,
            directory: &directory,
        };
        let effects = {
            let mut term = backend.lock();
            action(&mut self.view, &mut term, &context)
        };
        self.carry_out(at, &backend, effects)
    }

    /// Carries out what needs only the terminal and the platform, and returns the rest.
    fn carry_out(&self, at: &At, backend: &Arc<Backend>, effects: Vec<Effect>) -> Vec<Effect> {
        let mut left = Vec::new();
        for effect in effects {
            match effect {
                Effect::Type(bytes) => {
                    self.typed.set(true);
                    backend.write_user_input(bytes);
                }
                Effect::Write(bytes) => backend.write(bytes),
                Effect::OpenLink(link) => terminal::open_link(&link, at.services),
                Effect::OpenLook(look) => {
                    if let Some(link) = self.look(at.terminal, look) {
                        terminal::open_link(&link.target, at.services);
                    }
                }
                Effect::Copy(text) => at.services.copy(&text, Selection::Clipboard),
                Effect::CopyPrimary(text) => at.services.copy(&text, Selection::Primary),
                other => left.push(other),
            }
        }
        left
    }

    /// Looks for the file of a link on the thread for looks at the file system, for at most
    /// [`file_looks::TIME`]: a slow or hanging drive leaves the link out instead of holding up
    /// the window. The working directory is asked there as well, as it takes system calls.
    #[must_use]
    pub fn look(&self, terminal: TerminalId, look: Look) -> Option<Link> {
        let backend = terminal::backend(terminal)?;
        let schemes = terminal::options().unwrap_or_default().link_schemes;
        file_looks::within(file_looks::TIME, move || {
            look.resolve(&|| backend.working_directory(), &schemes)
        })
        .flatten()
    }

    /// A pressed key. A locked keyboard takes none.
    pub fn key(&mut self, at: &At, key: Key, physical: Physical, modifiers: Modifiers, text: &str) -> Vec<Effect> {
        if !at.keyboard {
            return Vec::new();
        }
        self.handle(at, |view, term, context| {
            view.key_at(term, key, physical, modifiers, text, context)
        })
    }

    /// Text that an input method composed, or that the system typed for a key.
    pub fn commit(&mut self, at: &At, text: &str) -> Vec<Effect> {
        let Some(backend) = terminal::backend(at.terminal).filter(|_| at.keyboard) else {
            return Vec::new();
        };
        let changes = {
            let mut term = backend.lock();
            let changes = view::typing_changes_view(&term);
            term.selection = None;
            changes
        };
        self.typed.set(true);
        backend.write_user_input(text.as_bytes().to_vec());
        // As with a key: the echo brings its own frame.
        if changes { vec![Effect::Refresh] } else { Vec::new() }
    }

    /// The pane got the keyboard or lost it: programs such as Vim and tmux hear of it, if they
    /// asked for it.
    pub fn focus(&self, at: &At, focused: bool) {
        let Some(backend) = terminal::backend(at.terminal) else {
            return;
        };
        let mut term = backend.lock();
        term.is_focused = focused;
        let wanted = term.mode().contains(TermMode::FOCUS_IN_OUT);
        drop(term);
        if wanted {
            backend.write(if focused {
                b"\x1b[I".to_vec()
            } else {
                b"\x1b[O".to_vec()
            });
        }
    }

    /// A mouse button went down at `x`, `y`. `middle_paste` says what the middle button
    /// pastes: the primary selection, the clipboard, or nothing.
    #[allow(clippy::too_many_arguments, reason = "the parts of one mouse event")]
    pub fn press(
        &mut self,
        at: &At,
        (x, y): (f64, f64),
        button: Option<MouseButton>,
        clicks: i32,
        modifiers: Modifiers,
        middle_paste: Option<bool>,
    ) -> Vec<Effect> {
        let geometry = at.geometry;
        let left = self.handle(at, |view, term, context| {
            let cell = geometry.cell(term, x, y);
            view.press(term, cell, button, clicks, modifiers, middle_paste, context)
        });
        if self.view.selecting() {
            self.press = Some((x, y));
        }
        left
    }

    /// The mouse moved over the terminal: that extends the selection, or goes to a program that
    /// wants the mouse.
    pub fn motion(&mut self, at: &At, (x, y): (f64, f64), modifiers: Modifiers) -> Vec<Effect> {
        let geometry = at.geometry;
        self.handle(at, |view, term, context| {
            let cell = geometry.cell(term, x, y);
            view.motion(term, cell, modifiers, context)
        })
    }

    /// A mouse button went up. A click, where the mouse stayed where the button went down,
    /// selects nothing; `auto_copy` puts a selection into the primary selection.
    pub fn release(
        &mut self,
        at: &At,
        (x, y): (f64, f64),
        button: Option<MouseButton>,
        modifiers: Modifiers,
        auto_copy: bool,
    ) -> Vec<Effect> {
        let press = self.press.take();
        let clicked = press.is_some_and(|(press_x, press_y)| (press_x - x).abs() < 3.0 && (press_y - y).abs() < 3.0);
        let geometry = at.geometry;
        self.handle(at, |view, term, context| {
            let point = Some(geometry.cell(term, x, y).0);
            view.release(term, point, button, modifiers, clicked, auto_copy, context)
        })
    }

    /// The wheel turned by `angle` in eighths of a degree, or a touchpad moved by `pixels`.
    /// With `alternate_scrolling`, programs on the alternate screen get arrow keys for it.
    pub fn wheel(
        &mut self,
        at: &At,
        (angle, pixels): (i32, i32),
        (x, y): (f64, f64),
        alternate_scrolling: bool,
    ) -> Vec<Effect> {
        let geometry = at.geometry;
        // The arrow keys that the wheel sends are input from the keyboard.
        let alternate_scrolling = alternate_scrolling && at.keyboard;
        let turn = view::wheel_turn(angle, pixels, geometry.cell_height);
        self.handle(at, |view, term, context| {
            let point = Some(geometry.cell(term, x, y).0);
            view.wheel(term, point, turn, alternate_scrolling, context)
        })
    }

    /// Whether [`Self::wheel`] scrolls the history, and is not for the program.
    pub fn wheel_scrolls(&mut self, at: &At, alternate_scrolling: bool) -> bool {
        let mut scrolls = false;
        self.handle(at, |_, term, context| {
            scrolls = View::wheel_scrolls(term, alternate_scrolling, context);
            Vec::new()
        });
        scrolls
    }

    /// The wheel turned with Ctrl held: the steps to zoom by.
    pub fn wheel_zoom(&mut self, geometry: &Geometry, (angle, pixels): (i32, i32)) -> i32 {
        self.view
            .wheel_zoom(view::wheel_turn(angle, pixels, geometry.cell_height))
    }

    /// Starts or ends the mode that selects with the keyboard. Its end drops the selection.
    pub fn toggle_selection_mode(&mut self, at: &At) -> Vec<Effect> {
        self.handle(at, |_, term, _| view::toggle_selection_mode(term))
    }

    /// Scrolls the view by `lines`, up for positive ones. Returns the lines that came in, or
    /// nothing at the end of the history, where nothing moves.
    #[must_use]
    pub fn scroll(&self, at: &At, lines: i32) -> Option<Scrolled> {
        let backend = terminal::backend(at.terminal)?;
        let mut term = backend.lock();
        let moved = view::scroll(&mut term, lines);
        if moved == 0 {
            return None;
        }
        let screen_lines = term.screen_lines() as i32;
        let (_, origin_y) = at.geometry.origin(term.columns(), term.screen_lines());
        drop(term);
        let count = moved.abs().min(screen_lines);
        let first = if moved > 0 { 0 } else { screen_lines - count };
        let height = at.geometry.cell_height;
        Some(Scrolled {
            y: origin_y + f64::from(first) * height,
            height: f64::from(count) * height,
        })
    }

    /// Scrolls to `position` of the scrollbar, from 0 at the top of the history to 1.
    #[must_use]
    pub fn scroll_to(&self, at: &At, position: f64) -> Option<Scrolled> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        let history = term.grid().history_size() as f64;
        let total = history + term.screen_lines() as f64;
        let offset = (history - position * total).round() as i32;
        let current = term.grid().display_offset() as i32;
        drop(term);
        self.scroll(at, offset - current)
    }

    /// Copies the selection to the clipboard, as text and, if the settings say so, with its
    /// colors for programs that take them. True if the selection is gone with it and has to be
    /// painted away.
    pub fn copy(&self, at: &At, bold_intense: bool) -> bool {
        let Some(backend) = terminal::backend(at.terminal) else {
            return false;
        };
        let options = terminal::options().unwrap_or_default();
        let term = backend.lock();
        let Some(text) = view::selected_text(&term, &options) else {
            return false;
        };
        let html = if options.copy_html {
            view::selection_html(&term, bold_intense)
        } else {
            String::new()
        };
        // The clipboard takes copies of both, which the terminal need not wait for.
        drop(term);
        at.services.copy_rich(&text, &html);
        if options.clear_on_copy {
            backend.lock().selection = None;
        }
        options.clear_on_copy
    }

    /// Searches from the selection, or from the cursor, and selects what it finds. Returns
    /// whether it found something.
    pub fn find(&mut self, at: &At, pattern: &str, backwards: bool, search: Search) -> bool {
        let Some(backend) = terminal::backend(at.terminal) else {
            return false;
        };
        let mut term = backend.lock();
        self.view.find(
            &mut term,
            pattern,
            backwards,
            search.case_sensitive,
            search.regular_expression,
            search.highlight_all,
        )
    }

    /// Searches while the pattern is typed: the nearest match above, within the screen and
    /// some lines of the history. `Some(false)` when the pattern finds nothing at all, and
    /// `None` when it found nothing so near, for [`Self::find`] to decide.
    pub fn find_near(&mut self, at: &At, pattern: &str, search: Search) -> Option<bool> {
        let backend = terminal::backend(at.terminal)?;
        let mut term = backend.lock();
        let lines = term.screen_lines() + NEAR;
        self.view.find_near(
            &mut term,
            pattern,
            search.case_sensitive,
            search.regular_expression,
            search.highlight_all,
            lines,
        )
    }

    /// Where the matches lie in the scrollback, in `rows` for the scrollbar.
    pub fn search_lines(&mut self, at: &At, rows: usize) -> Option<Vec<f64>> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        self.view.search_lines(&term, rows)
    }

    /// Whether a search shows all its matches.
    #[must_use]
    pub fn searches(&self) -> bool {
        self.view.searches()
    }

    /// Forgets the search, and keeps what it selected.
    pub fn clear_search(&mut self) {
        self.view.clear_search();
    }

    /// Forgets the search and what it selected.
    pub fn end_search(&mut self, at: &At) {
        if let Some(backend) = terminal::backend(at.terminal) {
            self.view.end_search(&mut backend.lock());
        }
    }

    #[must_use]
    pub fn has_selection(&self, at: &At) -> bool {
        terminal::backend(at.terminal)
            .is_some_and(|backend| backend.lock().selection.as_ref().is_some_and(|s| !s.is_empty()))
    }

    /// Whether a drag goes to the program in the terminal instead of selecting.
    #[must_use]
    pub fn mouse_taken(&self, at: &At) -> bool {
        at.keyboard && terminal::backend(at.terminal).is_some_and(|backend| backend.program_has_mouse())
    }

    /// The selected text as the settings want it copied.
    #[must_use]
    pub fn selection_text(&self, at: &At) -> Option<String> {
        let options = terminal::options().unwrap_or_default();
        terminal::backend(at.terminal).and_then(|backend| view::selected_text(&backend.lock(), &options))
    }

    /// Whether this place lies in the selection, as for a drag that takes the text along.
    #[must_use]
    pub fn selection_contains(&self, at: &At, (x, y): (f64, f64)) -> bool {
        terminal::backend(at.terminal).is_some_and(|backend| {
            let term = backend.lock();
            view::selection_contains(&term, at.geometry.cell(&term, x, y).0)
        })
    }

    pub fn clear_selection(&self, at: &At) {
        if let Some(backend) = terminal::backend(at.terminal) {
            backend.lock().selection = None;
        }
    }

    /// Selects the line of the cursor.
    pub fn select_line(&self, at: &At) {
        if let Some(backend) = terminal::backend(at.terminal) {
            view::select_line(&mut backend.lock());
        }
    }

    pub fn select_all(&self, at: &At) {
        if let Some(backend) = terminal::backend(at.terminal) {
            view::select_all(&mut backend.lock());
        }
    }

    /// Clears the lines above the screen, and gives their memory back later.
    pub fn clear_scrollback(&self, at: &At) {
        if let Some(backend) = terminal::backend(at.terminal) {
            backend.lock().clear_screen(ClearMode::Saved);
            crate::memory::release_later();
        }
    }

    /// The link at `x`, `y`; `files` also takes words that name files. Only finding it locks
    /// the terminal; the look for a file comes after, see [`Self::look`].
    #[must_use]
    pub fn link(&self, at: &At, (x, y): (f64, f64), files: bool) -> Option<Link> {
        crate::stats::count(crate::stats::Count::LinkLookups);
        let backend = terminal::backend(at.terminal)?;
        let options = terminal::options().unwrap_or_default();
        let found = {
            let term = backend.lock();
            let (point, _) = at.geometry.cell(&term, x, y);
            view::find_link(&term, point, files, &options)
        };
        match found? {
            Found::Link(link) => Some(link),
            Found::Look(look) => self.look(at.terminal, look),
        }
    }

    /// Where the line under the link at `x`, `y` goes.
    #[must_use]
    pub fn underline(&self, at: &At, point: (f64, f64), files: bool) -> Option<Underline> {
        self.line_under(at, &self.link(at, point, files)?)
    }

    /// Where the line under a link of [`Self::link`] goes.
    #[must_use]
    pub fn line_under(&self, at: &At, link: &Link) -> Option<Underline> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        let offset = term.grid().display_offset() as i32;
        let (origin_x, origin_y) = at.geometry.origin(term.columns(), term.screen_lines());
        drop(term);
        let Geometry {
            cell_width,
            cell_height,
            ..
        } = at.geometry;
        Some(Underline {
            x: origin_x + link.start.column.0 as f64 * cell_width,
            y: origin_y + f64::from(link.start.line.0 + offset + 1) * cell_height - 1.0,
            width: link.cells as f64 * cell_width,
        })
    }

    /// The word at `x`, `y` that may name a color, for the interface to read.
    #[must_use]
    pub fn color_word(&self, at: &At, (x, y): (f64, f64)) -> Option<String> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        let (point, _) = at.geometry.cell(&term, x, y);
        view::color_word_at(&term, point)
    }

    /// Whether the pointer at `x`, `y`, with Ctrl held or not, is over something else than
    /// last time: another cell, another scroll, size or text. Only then does a link under it
    /// need to be looked up again.
    pub fn hover_changed(&self, at: &At, (x, y): (f64, f64), control: bool) -> bool {
        let Some(backend) = terminal::backend(at.terminal) else {
            return true;
        };
        let hover = {
            let term = backend.lock();
            let (point, _) = at.geometry.cell(&term, x, y);
            Hover {
                line: point.line.0,
                column: point.column.0,
                scrolled: term.grid().display_offset(),
                columns: term.columns(),
                lines: term.screen_lines(),
                control,
                changes: backend.changes(),
            }
        };
        self.hover.replace(Some(hover)) != Some(hover)
    }

    /// The pointer left: the next one over the pane is a change.
    pub fn forget_hover(&self) {
        self.hover.set(None);
    }

    /// Finds the link numbers of a frame, with `term` locked for it: the web addresses at once.
    /// Returns the words on the screen to look for files among, if they changed; see
    /// [`Self::look_for_hint_files`].
    pub fn hints<T>(&mut self, term: &Term<T>, shown: bool) -> Option<Vec<HintWord>> {
        self.hints_shown = shown;
        if !shown {
            if !self.hint_words.is_empty() {
                self.hint_words.clear();
                self.view.set_hints(Vec::new());
            }
            return None;
        }
        let words = view::hint_words(term);
        if words == self.hint_words {
            return None;
        }
        self.view
            .set_hints(view::hint_links(&words, Some(Instant::now()), |_| None));
        self.hint_words.clone_from(&words);
        Some(words)
    }

    /// Looks for files among `words` on a thread of its own, for at most a moment, and hands
    /// what it found to `deliver`, which has to bring it to [`Self::hint_files`] on the thread
    /// of the interface.
    pub fn look_for_hint_files(
        &mut self,
        at: &At,
        words: Vec<HintWord>,
        deliver: impl FnOnce(HintFiles) + Send + 'static,
    ) {
        let Some(backend) = terminal::backend(at.terminal) else {
            return;
        };
        if self.hint_looking.swap(true, Ordering::AcqRel) {
            // Still looking for older words: the next frame after it ends tries again.
            self.hint_words.clear();
            return;
        }
        self.hint_generation += 1;
        let generation = self.hint_generation;
        let looking = Arc::clone(&self.hint_looking);
        let started = std::thread::Builder::new()
            .name("kudari-hints".to_string())
            .spawn(move || {
                let directory = backend.working_directory();
                let deadline = Instant::now() + HINT_FILES_TIME;
                let links = view::hint_links(&words, Some(deadline), |word| {
                    directory
                        .as_deref()
                        .and_then(|directory| view::existing_file(word, directory))
                });
                looking.store(false, Ordering::Release);
                deliver(HintFiles { generation, links });
            });
        if started.is_err() {
            self.hint_looking.store(false, Ordering::Release);
        }
    }

    /// Takes the link numbers with the files that a look found, unless a newer look started or
    /// the numbers went away meanwhile.
    pub fn hint_files(&mut self, found: HintFiles) {
        if found.generation == self.hint_generation && self.hints_shown {
            self.view.set_hints(found.links);
        }
    }

    /// Reads the terminal and its text for screen readers, which is made anew only after the
    /// text, the scroll or the size changed. `read` also gets the count of the text, which
    /// changes with it.
    pub fn read_screen<R>(&self, at: &At, read: impl FnOnce(&Term<Proxy>, &ScreenText, u64) -> R) -> Option<R> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        let key = (
            backend.changes(),
            term.grid().display_offset(),
            term.columns(),
            term.screen_lines(),
        );
        let mut cache = self.screen.borrow_mut();
        if cache.as_ref().is_none_or(|(made, _)| *made != key) {
            *cache = Some((key, ScreenText::new(&term)));
            self.screens.set(self.screens.get().wrapping_add(1));
        }
        let (_, screen) = cache.as_ref()?;
        Some(read(&term, screen, self.screens.get()))
    }

    /// Where the cursor is in the text for screen readers.
    #[must_use]
    pub fn reader_cursor(&self, at: &At) -> Option<usize> {
        self.read_screen(at, |term, screen, _| screen.cursor(term)).flatten()
    }

    /// Where the selection starts and ends in the text for screen readers.
    #[must_use]
    pub fn reader_selection(&self, at: &At) -> Option<(usize, usize)> {
        self.read_screen(at, |term, screen, _| screen.selection(term)).flatten()
    }

    /// The top left corner of the character at `offset` of the text for screen readers; it is
    /// a cell wide and high.
    #[must_use]
    pub fn reader_character(&self, at: &At, offset: usize) -> Option<(f64, f64)> {
        self.read_screen(at, |term, screen, _| {
            let (line, column) = screen.cell(offset);
            let (origin_x, origin_y) = at.geometry.origin(term.columns(), term.screen_lines());
            (
                origin_x + column as f64 * at.geometry.cell_width,
                origin_y + line as f64 * at.geometry.cell_height,
            )
        })
    }

    /// The offset in the text for screen readers of the character at `x`, `y`, if one is there.
    #[must_use]
    pub fn reader_offset_at(&self, at: &At, (x, y): (f64, f64)) -> Option<usize> {
        self.read_screen(at, |term, screen, _| {
            let (origin_x, origin_y) = at.geometry.origin(term.columns(), term.screen_lines());
            let column = ((x - origin_x) / at.geometry.cell_width).floor();
            let line = ((y - origin_y) / at.geometry.cell_height).floor();
            let inside =
                (0.0..term.columns() as f64).contains(&column) && (0.0..term.screen_lines() as f64).contains(&line);
            inside.then(|| screen.offset(line as usize, column as usize))
        })
        .flatten()
    }

    /// The output since screen readers were told last, without the echo of what the user
    /// typed. `restart` only notes where the cursor is now.
    #[must_use]
    pub fn new_output(&self, at: &At, restart: bool) -> Option<String> {
        let backend = terminal::backend(at.terminal)?;
        let term = backend.lock();
        let typed = self.take_typed();
        let mut output = self.new_output.borrow_mut();
        if restart {
            *output = NewOutput::default();
        }
        output.take(&term, typed)
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    #[test]
    fn the_state_tells_the_scrollbar_and_the_cursor() {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 4), VoidListener);
        let empty = State::of(&term);
        assert_eq!(empty.scrollbar(), (0.0, 1.0), "nothing to scroll");
        Processor::<StdSyncHandler>::new().advance(&mut term, b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8");
        let end = State::of(&term);
        assert_eq!(end.scrollbar(), (0.5, 0.5));
        assert_eq!((end.cursor_line(), end.cursor.column.0), (3, 1));
        term.scroll_display(Scroll::Delta(1));
        assert_eq!(State::of(&term).scrollbar(), (0.375, 0.5));
        // The cursor is below the screen now.
        term.scroll_display(Scroll::Top);
        let top = State::of(&term);
        assert_eq!((top.scrollbar(), top.cursor_line()), ((0.0, 0.5), 3));
    }

    #[test]
    fn the_state_tells_where_the_cursor_is_and_whether_it_blinks() {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 4), VoidListener);
        let mut processor = Processor::<StdSyncHandler>::new();
        processor.advance(&mut term, b"1\r\n2\r\n3\r\n4\r\n5\r\n6\x1b[2;1H\x1b[1 q");
        assert_eq!(State::of(&term).cursor_line(), 1);
        assert!(State::of(&term).blinks);
        term.scroll_display(Scroll::Delta(1));
        assert_eq!(State::of(&term).cursor_line(), 2);
        // Nothing blinks that nobody sees.
        term.scroll_display(Scroll::Bottom);
        processor.advance(&mut term, b"\x1b[?25l");
        assert!(!State::of(&term).blinks);
        assert!(!State::of(&term).selection_mode);
        term.toggle_vi_mode();
        assert!(State::of(&term).selection_mode);
    }
}
