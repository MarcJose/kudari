// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What lies over the terminals and between them, for an interface to draw with its own means.

use alacritty_terminal::vte::ansi::Rgb;

use super::mouse::{Drag, holds};
use super::{Surface, Terminal, Toolkit, setting_color};
use crate::colors;
use crate::render::Rect;
use crate::sessions::TerminalId;

/// The shortest handle of a scrollbar.
const SHORTEST: f64 = 30.0;
/// Between the handle and the ends of its scrollbar.
const END: f64 = 2.0;

/// A part over the terminals, in pixels of the interface on the surface. Each lies over those
/// before it.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape<C> {
    Fill {
        rect: Rect,
        /// That of its round corners.
        radius: f64,
        color: Rgb,
        /// From 0 to 1.
        alpha: f64,
    },
    /// A line of one pixel around the inside of `rect`.
    Frame { rect: Rect, color: Rgb },
    /// A line of text with its top left corner at `place`.
    Text {
        text: String,
        place: (f64, f64),
        color: Rgb,
        /// The fonts of its terminal.
        choice: C,
    },
}

impl<C> Shape<C> {
    fn fill(rect: Rect, color: Rgb, alpha: f64) -> Self {
        Self::Fill {
            rect,
            radius: 0.0,
            color,
            alpha,
        }
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect { x, y, width, height }
}

impl<T: Toolkit> Surface<T> {
    /// What to draw over the frames: the splitters, the line under a link, the scrollbars, what
    /// marks a terminal, the text of an input method and the new size of a terminal.
    pub fn shapes(&self) -> Vec<Shape<T::Choice>> {
        let ink = colors::active().foreground;
        let mut shapes = Vec::new();
        let layout = self.model.as_ref().and_then(|model| model.layout.as_ref());
        for handle in layout.iter().flat_map(|(layout, _)| &layout.handles) {
            let part = handle.rect;
            let part = rect(part.x.into(), part.y.into(), part.width.into(), part.height.into());
            shapes.push(Shape::fill(part, ink, 0.25));
        }
        for (id, terminal) in self.terminals.iter().filter(|(_, terminal)| terminal.shown) {
            self.mark(*id, terminal, &mut shapes);
        }
        shapes
    }

    fn mark(&self, id: TerminalId, terminal: &Terminal<T>, shapes: &mut Vec<Shape<T::Choice>>) {
        let settings = self.runner.settings();
        let active = self.active == Some(id);
        let scheme = colors::active();
        let (paper, ink) = (scheme.background, scheme.foreground);
        let text = terminal.text();
        if let Some(line) = terminal.link {
            let line = rect(text.x + line.x, text.y + line.y, line.width, 1.0);
            shapes.push(Shape::fill(line, ink, 1.0));
        }
        if let Some((mark, _)) = &terminal.mark {
            let mark = rect(text.x, text.y + mark.y, 3.0, mark.height);
            shapes.push(Shape::fill(mark, self.accent(), 1.0));
        }
        self.scrollbar(terminal, shapes);
        let bar = terminal.bar(self.bars_left());
        let whole = rect(text.x.min(bar.x), text.y, text.width + bar.width, text.height);
        if settings.dim_inactive && !active {
            let black = Rgb { r: 0, g: 0, b: 0 };
            shapes.push(Shape::fill(
                whole,
                black,
                f64::from(settings.dim_value.clamp(0, 255)) / 255.0,
            ));
        }
        if settings.border_when_active && active && self.foreground {
            let color = setting_color(&settings.focus_border_color, self.accent());
            shapes.push(Shape::Frame { rect: whole, color });
        }
        if let Some(flash) = self.flash.as_ref().filter(|flash| flash.terminal == id) {
            shapes.push(Shape::fill(whole, flash.color, flash.alpha));
        }
        let write = |text: &str, place, color| Shape::Text {
            text: text.to_owned(),
            place,
            color,
            choice: terminal.choice.clone(),
        };
        let size = |text: &str| self.runner.front().text_size(&terminal.choice, text);
        if active && !self.preedit.is_empty() {
            let cursor = terminal.cursor();
            let wide = size(&self.preedit).0;
            shapes.push(Shape::fill(rect(cursor.x, cursor.y, wide, cursor.height), paper, 1.0));
            shapes.push(write(&self.preedit, (cursor.x, cursor.y), ink));
            let line = rect(cursor.x, cursor.y + cursor.height - 1.0, wide, 1.0);
            shapes.push(Shape::fill(line, ink, 1.0));
        }
        if let Some((columns, lines)) = terminal.size.filter(|_| self.resized.is_some()) {
            let label = format!("{columns} \u{d7} {lines}");
            let (wide, high) = size(&label);
            let plate = rect(
                text.x + (text.width - wide) / 2.0 - 12.0,
                text.y + (text.height - high) / 2.0 - 6.0,
                wide + 24.0,
                high + 12.0,
            );
            shapes.push(Shape::Fill {
                rect: plate,
                radius: 4.0,
                color: ink,
                alpha: 0.85,
            });
            shapes.push(write(&label, (plate.x + 12.0, plate.y + 6.0), paper));
        }
    }

    /// The scrollbar with the matches of a search. Its handle grows under the pointer.
    fn scrollbar(&self, terminal: &Terminal<T>, shapes: &mut Vec<Shape<T::Choice>>) {
        let settings = self.runner.settings();
        let bar = terminal.bar(self.bars_left());
        let Some(state) = terminal.state.filter(|_| bar.width > 0.0) else {
            return;
        };
        let alpha = f64::from(settings.search_line_opacity.clamp(0, 100)) / 100.0;
        let yellow = Rgb { r: 255, g: 255, b: 0 };
        let color = setting_color(&settings.search_line_color, yellow);
        shapes.extend(terminal.matches.iter().map(|at| {
            let line = rect(bar.x + 2.0, bar.y + (at * bar.height).floor(), bar.width - 4.0, 1.0);
            Shape::fill(line, color, alpha)
        }));
        let (position, size) = state.scrollbar();
        if size >= 1.0 {
            return;
        }
        let held = matches!(self.drag, Some(Drag::Scrollbar(_)));
        let near = self.pointer.is_some_and(|place| holds(&bar, place));
        let (thin, thick) = self.runner.front().scrollbar();
        let wide = if held || near { thick } else { thin };
        let room = (bar.height - 2.0 * END).max(0.0);
        let long = (size * room).max(SHORTEST).min(room);
        shapes.push(Shape::Fill {
            rect: rect(
                bar.x + (bar.width - wide) / 2.0,
                bar.y + END + (position * room).min(room - long),
                wide,
                long,
            ),
            radius: wide / 2.0,
            color: colors::active().foreground,
            alpha: 0.55,
        });
    }

    /// The cell with the cursor of the active terminal, for the lists of input methods.
    pub fn cursor(&self) -> Option<Rect> {
        let terminal = self.terminals.get(&self.active?)?;
        Some(terminal.cursor())
    }
}

impl<T: Toolkit> Terminal<T> {
    fn cursor(&self) -> Rect {
        let place = &self.place;
        let (columns, lines) = self.size.unwrap_or((1, 1));
        let origin = place.origin(columns.into(), lines.into());
        let (column, line) = self
            .state
            .map_or((0, 0), |state| (state.cursor.column.0, state.cursor_line()));
        Rect {
            x: self.corner.0 + origin.0 + column as f64 * place.cell_width,
            y: self.corner.1 + origin.1 + line as f64 * place.cell_height,
            width: place.cell_width,
            height: place.cell_height,
        }
    }
}
