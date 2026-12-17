// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! A terminal as the interface shows it: what keys, input methods, the mouse and the wheel do in
//! it, in the pixels of the interface. The [`View`] works in cells; the pane finds the cells,
//! locks the terminal for it, and carries out what needs nothing but the terminal and the
//! [`Services`] of the platform. The interface draws, and shows the rest.

use std::cell::Cell;
use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::term::{Term, TermMode};

use crate::file_looks;
use crate::input::{Key, Modifiers, MouseButton};
use crate::services::{Selection, Services};
use crate::sessions::TerminalId;
use crate::terminal::{self, Backend, Proxy};
use crate::view::{self, Context, Effect, Link, Look, Physical, View};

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

/// The state of a pane besides its terminal.
#[derive(Default)]
pub struct Pane {
    view: View,
    /// Where the left button went down, to tell a click from a selection.
    press: Option<(f64, f64)>,
    /// Whether the user typed since [`Pane::take_typed`], whose echo a screen reader says itself.
    typed: Cell<bool>,
}

impl Pane {
    #[must_use]
    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn view_mut(&mut self) -> &mut View {
        &mut self.view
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

    /// The wheel turned with Ctrl held: the steps to zoom by.
    pub fn wheel_zoom(&mut self, geometry: &Geometry, (angle, pixels): (i32, i32)) -> i32 {
        self.view
            .wheel_zoom(view::wheel_turn(angle, pixels, geometry.cell_height))
    }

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
}
