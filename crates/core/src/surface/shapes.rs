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
/// Between a text on a plate and the sides of it, beside and above it.
const PLATE: (f64, f64) = (12.0, 6.0);
/// The preview of a color.
const SWATCH: (f64, f64) = (54.0, 18.0);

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

/// `text` in lines of at most `room` pixels, with the width that `measure` tells. It breaks anywhere.
fn broken(text: &str, room: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    let mut left: Vec<char> = text.chars().collect();
    let mut lines = Vec::new();
    // As many as fit if they are as wide as most.
    let most = (room / measure("0").max(1.0)).floor().max(1.0) as usize;
    while !left.is_empty() {
        let line = |count: usize| left.iter().take(count).collect::<String>();
        let (mut fits, mut over) = (1, most.min(left.len()) + 1);
        // Where all of them fit, as mostly, one look is enough.
        let mut next = over - 1;
        while over - fits > 1 {
            if measure(&line(next)) <= room {
                fits = next;
            } else {
                over = next;
            }
            next = fits.midpoint(over);
        }
        lines.push(line(fits));
        left.drain(..fits);
    }
    lines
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
        for terminal in self.terminals.values().filter(|terminal| terminal.shown) {
            self.address(terminal, &mut shapes);
        }
        self.swatch(&mut shapes);
        shapes
    }

    /// The address of the link under the pointer, where its text says something else: all of it, as a
    /// part left out could be the host.
    fn address(&self, terminal: &Terminal<T>, shapes: &mut Vec<Shape<T::Choice>>) {
        let address = terminal.address.as_ref().filter(|address| address.due.is_none());
        let Some((address, line)) = address.zip(terminal.link) else {
            return;
        };
        let size = |text: &str| self.runner.front().text_size(&terminal.choice, text);
        let (width, height, _) = self.sides;
        let room = (width - 4.0 * PLATE.0).max(1.0);
        let lines = broken(&address.text, room, |text| size(text).0);
        let wide = lines.iter().map(|line| size(line).0).fold(0.0, f64::max);
        let high = size("0").1;
        let plate = (wide + 2.0 * PLATE.0, high * lines.len() as f64 + 2.0 * PLATE.1);
        let (x, below) = (terminal.corner.0 + line.x, terminal.corner.1 + line.y + END);
        let above = below - terminal.place.cell_height - 2.0 * END - plate.1;
        let y = if below + plate.1 > height && above >= 0.0 {
            above
        } else {
            below
        };
        let corner = (x.min(width - plate.0 - END).max(END), y.min(height - plate.1).max(0.0));
        let scheme = colors::active();
        shapes.push(Shape::Fill {
            rect: rect(corner.0, corner.1, plate.0, plate.1),
            radius: 4.0,
            color: scheme.foreground,
            alpha: 1.0,
        });
        shapes.extend(lines.into_iter().enumerate().map(|(number, text)| Shape::Text {
            text,
            place: (corner.0 + PLATE.0, corner.1 + PLATE.1 + number as f64 * high),
            color: scheme.background,
            choice: terminal.choice.clone(),
        }));
    }

    /// The color that the word under the pointer names, beside it.
    fn swatch(&self, shapes: &mut Vec<Shape<T::Choice>>) {
        let Some((color, (x, y))) = self.swatch.zip(self.pointer) else {
            return;
        };
        let (width, height, _) = self.sides;
        let (wide, high) = SWATCH;
        let (x, y) = ((x + high).min(width - wide), (y + high).min(height - high));
        for (edge, color) in [(0.0, colors::active().foreground), (1.0, color)] {
            shapes.push(Shape::Fill {
                rect: rect(x + edge, y + edge, wide - 2.0 * edge, high - 2.0 * edge),
                radius: 3.0 - edge,
                color,
                alpha: 1.0,
            });
        }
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
                text.x + (text.width - wide) / 2.0 - PLATE.0,
                text.y + (text.height - high) / 2.0 - PLATE.1,
                wide + 2.0 * PLATE.0,
                high + 2.0 * PLATE.1,
            );
            shapes.push(Shape::Fill {
                rect: plate,
                radius: 4.0,
                color: ink,
                alpha: 0.85,
            });
            shapes.push(write(&label, (plate.x + PLATE.0, plate.y + PLATE.1), paper));
        }
    }

    /// The scrollbar with the matches of a search and the marks of the user. Its handle grows under the pointer.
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
        let red = Rgb { r: 255, g: 0, b: 0 };
        let (color, high) = (
            setting_color(&settings.marker_color, red),
            (self.marker_height() * bar.height).max(2.0),
        );
        shapes.extend(terminal.markers.iter().map(|at| {
            let mark = rect(bar.x, bar.y + at * bar.height - high / 2.0, bar.width, high);
            Shape::fill(mark, color, 0.75)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_breaks_without_losing_anything() {
        // As in a font with cells: some characters take two.
        let measure = |text: &str| {
            let cells = text.chars().map(|character| if character.is_ascii() { 1 } else { 2 });
            10.0 * f64::from(cells.sum::<i32>())
        };
        assert_eq!(broken("abcdefg", 30.0, measure), ["abc", "def", "g"]);
        assert_eq!(broken("a中中b", 30.0, measure), ["a中", "中b"]);
        assert_eq!(broken("中中", 10.0, measure), ["中", "中"], "at least one");
        assert!(broken("", 30.0, measure).is_empty());
    }
}
