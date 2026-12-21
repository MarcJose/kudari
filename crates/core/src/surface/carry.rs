// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the mouse carries: selected text out of a terminal, files and text into one, and a selection
//! beyond the edge of its terminal.

use std::time::Instant;

use serde_json::Value;

use super::mouse::Motion;
use super::{ROLL, Surface, Toolkit};
use crate::input::{Modifiers, MouseButton};
use crate::pane::At;
use crate::sessions::TerminalId;

impl<T: Toolkit> Surface<T> {
    /// Whether the button went down on selected text, to carry it away, with Ctrl held if the
    /// settings want that. With Alt, a new selection starts in any case.
    pub(super) fn can_carry(&self, id: TerminalId, motion: Motion) -> bool {
        let needs_control = self.runner.settings().drag_needs_ctrl;
        if motion.held.contains(Modifiers::ALT) || needs_control && !motion.held.contains(Modifiers::CONTROL) {
            return false;
        }
        self.terminals.get(&id).is_some_and(|terminal| {
            let at = At {
                terminal: id,
                keyboard: true,
                geometry: terminal.place,
                services: self.runner.front(),
            };
            let point = terminal.inside((motion.x, motion.y));
            terminal.pane.has_selection(&at) && terminal.pane.selection_contains(&at, point)
        })
    }

    /// The mouse moved with selected text, which it carries from some way on.
    pub(super) fn carry(&mut self, id: TerminalId, from: (f64, f64), to: (f64, f64)) {
        if (to.0 - from.0).abs() + (to.1 - from.1).abs() <= self.runner.front().drag_distance() {
            return;
        }
        self.drag = None;
        self.carried = self.act(id, |pane, at| pane.selection_text(at));
    }

    /// The text that the interface has to let the user drag from here on, asked after each
    /// [`Self::moved`]. The button that goes up then belongs to that.
    pub fn take_carried(&mut self) -> Option<String> {
        self.carried.take()
    }

    /// Files, or addresses of something else, were dropped at a place of the surface. Gives the menu
    /// that has to open there, if the settings want one; see [`crate::runner::Runner::drop_files`].
    pub fn drop_files(&mut self, place: (f64, f64), paths: Vec<String>) -> Option<Value> {
        let id = self.dropped_on(place)?;
        self.runner.drop_files(id, paths)
    }

    /// Text was dropped, which is pasted, with the question for text of several lines.
    pub fn drop_text(&mut self, place: (f64, f64), text: String) {
        if let Some(id) = self.dropped_on(place) {
            self.runner.paste_text(id, text);
        }
    }

    fn dropped_on(&mut self, place: (f64, f64)) -> Option<TerminalId> {
        let id = self.hit(place).or_else(|| self.hit_bar(place))?;
        self.activate(id);
        self.pace.input(Instant::now());
        Some(id)
    }

    /// Has a selection scroll on while the pointer is beyond the upper or lower edge of its terminal.
    pub(super) fn watch_edges(&mut self, id: TerminalId, button: MouseButton) {
        let selects = |id| {
            self.terminals
                .get(&id)
                .is_some_and(|terminal| terminal.pane.view().selecting())
        };
        if button == MouseButton::Left && self.beyond(id) != 0 && selects(id) {
            self.roll.get_or_insert(Instant::now() + ROLL);
        } else {
            self.roll = None;
        }
    }

    /// The line to scroll by: one up or down where the pointer is above or below the terminal. The
    /// window often stands at the edge of the screen, where the pointer goes no further.
    fn beyond(&self, id: TerminalId) -> i32 {
        let Some((terminal, (_, y))) = self.terminals.get(&id).zip(self.pointer) else {
            return 0;
        };
        let (_, y) = terminal.inside((0.0, y));
        i32::from(y < 1.0) - i32::from(y > terminal.place.height)
    }

    /// The time for the next line came.
    pub(super) fn roll(&mut self, now: Instant) {
        self.roll = None;
        let Some((super::mouse::Drag::Text(id, _), (x, y))) = self.drag.zip(self.pointer) else {
            return;
        };
        let lines = self.beyond(id);
        self.scroll(id, |pane, at| pane.scroll(at, lines));
        self.move_over(
            id,
            Motion {
                x,
                y,
                held: Modifiers::NONE,
            },
        );
        self.roll = Some(now + ROLL);
    }
}
