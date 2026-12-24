// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The mouse: clicks, selections, links, scrollbars and the splitters between terminals.

use std::time::{Duration, Instant};

use super::{ADDRESS, Address, Surface, Toolkit};
use crate::color_names;
use crate::input::{Modifiers, MouseButton};
use crate::menus::{self, Terminal as MenuTerminal};
use crate::pane::At;
use crate::process::Signal;
use crate::render::Rect;
use crate::services::{Feature, Selection};
use crate::sessions::{Orientation, TerminalId};
use crate::terminal;

/// How near to a splitter the mouse takes it.
const REACH: f64 = 3.0;
/// How far apart two clicks may be to count as a double click.
const NEAR: f64 = 4.0;
/// How near to the middle of a small mark on the scrollbar a double click takes it away.
const MARKER_REACH: f64 = 3.0;

/// The shape of the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Arrow,
    Text,
    /// Over a link.
    Hand,
    /// Over a splitter between terminals side by side.
    LeftRight,
    /// Over one between terminals above each other.
    UpDown,
}

/// Where the mouse is on the surface, in pixels of the interface, and the keys held with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub x: f64,
    pub y: f64,
    pub held: Modifiers,
}

impl Motion {
    fn place(self) -> (f64, f64) {
        (self.x, self.y)
    }
}

/// How far the wheel turned, up for positive ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wheel {
    /// Of a notch, as in [`crate::view::WHEEL_NOTCH`].
    Angle(i32),
    /// Pixels of a touchpad.
    Pixels(i32),
}

impl Wheel {
    fn parts(self) -> (i32, i32) {
        match self {
            Self::Angle(angle) => (angle, 0),
            Self::Pixels(pixels) => (0, pixels),
        }
    }
}

/// How much slower the history gets each second as it scrolls on, as a power of e. GTK has the same.
const FRICTION: f64 = 4.0;

/// The history of a terminal scrolls on after the fingers left the touchpad.
pub(super) struct Glide {
    id: TerminalId,
    /// Pixels a second, up for positive ones.
    speed: f64,
    /// The pixels that are no whole line yet.
    rest: f64,
    pub(super) last: Instant,
}

impl Glide {
    /// The lines that it moved by until now.
    fn advance(&mut self, now: Instant, line: f64) -> i32 {
        let seconds = now.saturating_duration_since(self.last).as_secs_f64();
        let slower = self.speed * (-FRICTION * seconds).exp();
        self.rest += (self.speed - slower) / FRICTION;
        self.speed = slower;
        self.last = now;
        let lines = (self.rest / line).trunc();
        self.rest -= lines * line;
        lines as i32
    }

    /// Whether it still gets to another line.
    fn goes_on(&self, line: f64) -> bool {
        (self.rest + self.speed / FRICTION).abs() >= line
    }
}

/// What the mouse holds.
#[derive(Clone, Copy)]
pub(super) enum Drag {
    Splitter {
        index: usize,
        orientation: Orientation,
        from: (f64, f64),
    },
    Scrollbar(TerminalId),
    Text(TerminalId, MouseButton),
    /// The selection of a terminal, from where the button went down on it.
    Selection(TerminalId, (f64, f64)),
}

/// Counts the clicks at one place.
#[derive(Default)]
pub(super) struct Clicks {
    last: Option<(Instant, f64, f64, MouseButton)>,
    count: i32,
}

impl Clicks {
    /// The number of this click: 1, 2 or 3, and 1 again after it.
    fn add(&mut self, now: Instant, (x, y): (f64, f64), button: MouseButton, soon: Duration) -> i32 {
        let again = self.last.is_some_and(|(when, left, top, before)| {
            before == button
                && now.saturating_duration_since(when) < soon
                && (left - x).abs() <= NEAR
                && (top - y).abs() <= NEAR
        });
        self.count = if again { self.count % 3 + 1 } else { 1 };
        self.last = Some((now, x, y, button));
        self.count
    }
}

pub(super) fn holds(rect: &Rect, (x, y): (f64, f64)) -> bool {
    (rect.x..rect.x + rect.width).contains(&x) && (rect.y..rect.y + rect.height).contains(&y)
}

impl<T: Toolkit> Surface<T> {
    /// The shape that the pointer has to have now.
    pub fn pointer(&self) -> Pointer {
        self.shape
    }

    /// The terminal at a place of the surface, without its scrollbar.
    pub(super) fn hit(&self, place: (f64, f64)) -> Option<TerminalId> {
        let mut shown = self.terminals.iter().filter(|(_, terminal)| terminal.shown);
        shown
            .find(|(_, terminal)| holds(&terminal.text(), place))
            .map(|(id, _)| *id)
    }

    pub(super) fn hit_bar(&self, place: (f64, f64)) -> Option<TerminalId> {
        let left = self.bars_left();
        let mut shown = self.terminals.iter().filter(|(_, terminal)| terminal.shown);
        shown
            .find(|(_, terminal)| holds(&terminal.bar(left), place))
            .map(|(id, _)| *id)
    }

    fn hit_splitter(&self, (x, y): (f64, f64)) -> Option<(usize, Orientation)> {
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

    /// Marks a place on the scrollbar, or takes the mark there away.
    fn set_marker(&mut self, id: TerminalId, y: f64) {
        let left = self.bars_left();
        let part = self.marker_height();
        let Some(terminal) = self.terminals.get_mut(&id) else {
            return;
        };
        let bar = terminal.bar(left);
        let half = part * bar.height / 2.0;
        let place = |at: f64| bar.y + at * bar.height;
        let before = terminal.markers.len();
        terminal
            .markers
            .retain(|at| (place(*at) - y).abs() > half.max(MARKER_REACH));
        if terminal.markers.len() == before {
            terminal.markers.push((y - bar.y) / bar.height.max(1.0));
        }
        self.redraw = true;
    }

    /// How much of the scrollbar a mark covers, from 0 to 1.
    pub(super) fn marker_height(&self) -> f64 {
        f64::from(self.runner.settings().marker_size.clamp(0, 100)) / 100.0
    }

    /// Scrolls so that the middle of the handle is at `y`.
    fn jump(&mut self, id: TerminalId, y: f64) {
        let Some(terminal) = self.terminals.get(&id) else {
            return;
        };
        let size = terminal.state.map_or(1.0, |state| state.scrollbar().1);
        let position = (y - terminal.corner.1) / terminal.place.height.max(1.0) - size / 2.0;
        self.scroll(id, |pane, at| {
            let _ = pane.scroll_to(at, position.clamp(0.0, 1.0));
            None
        });
    }

    pub(super) fn activate(&mut self, id: TerminalId) {
        if self.active != Some(id) {
            self.runner.update(|app| app.terminal_clicked(id));
            self.runner.update(|app| app.activate_terminal(id));
        }
    }

    /// A button went down, over a terminal, a scrollbar or the line between two terminals.
    pub fn pressed(&mut self, motion: Motion, button: MouseButton) {
        let place = motion.place();
        let now = Instant::now();
        self.pace.input(now);
        self.glide = None;
        // What was dragged before may have ended without a word, as when a pen leaves.
        self.let_go();
        if button == MouseButton::Left {
            if let Some((index, orientation)) = self.hit_splitter(place) {
                self.splitter = true;
                self.drag = Some(Drag::Splitter {
                    index,
                    orientation,
                    from: place,
                });
                return;
            }
            if let Some(id) = self.hit_bar(place) {
                self.drag = Some(Drag::Scrollbar(id));
                if self.clicks.add(now, place, button, self.runner.front().double_click()) == 2 {
                    self.set_marker(id, motion.y);
                }
                self.jump(id, motion.y);
                return;
            }
        }
        let Some(id) = self.hit(place) else {
            return;
        };
        if button == MouseButton::Left && self.can_carry(id, motion) {
            self.drag = Some(Drag::Selection(id, place));
            return;
        }
        self.activate(id);
        self.drag = Some(Drag::Text(id, button));
        if button == MouseButton::Right && !motion.held.contains(Modifiers::SHIFT) {
            return;
        }
        let clicks = self.clicks.add(now, place, button, self.runner.front().double_click());
        let middle = match self.runner.settings().middle_click_paste.as_str() {
            "none" => None,
            source => Some(source == "selection"),
        };
        self.on(id, |terminal, at| {
            let point = terminal.inside(place);
            terminal
                .pane
                .press(at, point, Some(button), clicks, motion.held, middle)
        });
    }

    /// The mouse moved, with a button held or without.
    pub fn moved(&mut self, motion: Motion) {
        let place = motion.place();
        let before = self.pointer.replace(place);
        match self.drag {
            Some(Drag::Splitter {
                index,
                orientation,
                from,
            }) => self.move_splitter(index, orientation, from, place),
            Some(Drag::Scrollbar(id)) => self.jump(id, motion.y),
            Some(Drag::Text(id, button)) => {
                self.move_over(id, motion);
                self.watch_edges(id, button);
            }
            Some(Drag::Selection(id, from)) => self.carry(id, from, place),
            None => {
                let id = self.hit(place);
                let entered = before.is_none_or(|before| self.hit(before) != id);
                if let Some(id) = id {
                    if entered && self.runner.settings().focus_follows_mouse {
                        self.activate(id);
                    }
                    self.move_over(id, motion);
                }
                // The preview of a color goes along.
                if self.swatch.is_some() || before.and_then(|before| self.hit_bar(before)) != self.hit_bar(place) {
                    self.redraw = true;
                }
                self.hover(motion.held);
            }
        }
    }

    fn move_splitter(&mut self, index: usize, orientation: Orientation, from: (f64, f64), to: (f64, f64)) {
        let delta = match orientation {
            Orientation::Horizontal => to.0 - from.0,
            Orientation::Vertical => to.1 - from.1,
        };
        // Whole pixels move it; the rest counts for the next time.
        let whole = delta.trunc();
        if whole.abs() < 1.0 {
            return;
        }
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

    pub(super) fn move_over(&mut self, id: TerminalId, motion: Motion) {
        self.on(id, |terminal, at| {
            let point = terminal.inside(motion.place());
            terminal.pane.motion(at, point, motion.held)
        });
    }

    /// Marks the link under the pointer, and gives the pointer its shape.
    pub(super) fn hover(&mut self, held: Modifiers) {
        let Some(place) = self.pointer else {
            return;
        };
        let over = self.hit(place);
        let settings = self.runner.settings();
        let control = held.contains(Modifiers::CONTROL);
        let (links, files) = (control || settings.underline_links, control || settings.underline_files);
        let (mut on_link, names_colors) = (false, settings.color_filter);
        let swatch = self.swatch.take_if(|_| over.is_none());
        for (id, terminal) in self.terminals.iter_mut().filter(|(_, terminal)| terminal.shown) {
            let before = terminal.link;
            if Some(*id) == over {
                let at = At {
                    terminal: *id,
                    keyboard: true,
                    geometry: terminal.place,
                    services: self.runner.front(),
                };
                let point = terminal.inside(place);
                if terminal.pane.hover_changed(&at, point, control) {
                    let link = links.then(|| terminal.pane.link(&at, point, files)).flatten();
                    terminal.link = link.as_ref().and_then(|link| terminal.pane.line_under(&at, link));
                    let before = terminal.address.take();
                    terminal.address = link.and_then(|link| link.hint).map(|text| match before {
                        Some(before) if before.text == text => before,
                        _ => Address {
                            text,
                            due: Some(Instant::now() + ADDRESS),
                        },
                    });
                    let word = names_colors.then(|| terminal.pane.color_word(&at, point)).flatten();
                    let color = word.and_then(|word| color_names::color(&word));
                    self.redraw |= self.swatch != color;
                    self.swatch = color;
                }
                on_link = terminal.link.is_some();
            } else {
                terminal.link = None;
                terminal.address = None;
                terminal.pane.forget_hover();
            }
            self.redraw |= terminal.link != before;
        }
        self.redraw |= swatch.is_some();
        self.shape = match self.hit_splitter(place) {
            Some((_, Orientation::Horizontal)) => Pointer::LeftRight,
            Some((_, Orientation::Vertical)) => Pointer::UpDown,
            None if on_link => Pointer::Hand,
            None if over.is_some() => Pointer::Text,
            None => Pointer::Arrow,
        };
    }

    /// The pointer left the surface.
    pub fn left(&mut self) {
        self.pointer = None;
        self.swatch = None;
        for terminal in self.terminals.values_mut() {
            terminal.link = None;
            terminal.address = None;
            terminal.pane.forget_hover();
        }
        self.redraw = true;
    }

    /// The button of [`Self::pressed`] went up. True where the menu of the terminal has to open
    /// there, with what [`Self::menu`] gives.
    pub fn released(&mut self, motion: Motion) -> bool {
        let place = motion.place();
        let shift = motion.held.contains(Modifiers::SHIFT);
        let drag = self.drag.take();
        self.roll = None;
        self.redraw = true;
        match drag {
            Some(Drag::Splitter { .. }) => {
                self.splitter = false;
                self.resize();
            }
            Some(Drag::Text(id, button)) => {
                if button == MouseButton::Right && !shift {
                    return self.right_click(id, place);
                }
                // Without a primary selection, the selected text would go nowhere.
                let copies = self.runner.settings().auto_copy_selection
                    && self.runner.front().supports(Feature::PrimarySelection);
                self.on(id, |terminal, at| {
                    let point = terminal.inside(place);
                    terminal.pane.release(at, point, Some(button), motion.held, copies)
                });
                return button == MouseButton::Right && self.hit(place) == Some(id);
            }
            Some(Drag::Scrollbar(_) | Drag::Selection(..)) | None => {}
        }
        false
    }

    /// Pastes where the settings ask for it, else the menu opens, if the pointer is still there.
    fn right_click(&mut self, id: TerminalId, place: (f64, f64)) -> bool {
        if self.hit(place) != Some(id) {
            return false;
        }
        match self.runner.settings().right_click_paste.as_str() {
            "none" => return true,
            "selection" => self.runner.paste(id, Selection::Primary),
            _ => self.runner.paste(id, Selection::Clipboard),
        }
        false
    }

    /// The mouse was taken away, as by another program.
    pub fn let_go(&mut self) {
        self.roll = None;
        if let Some(Drag::Splitter { .. }) = self.drag.take() {
            self.splitter = false;
            self.resize();
        }
    }

    /// The wheel turned: it scrolls, changes the size of the font, or goes to the program.
    pub fn turned(&mut self, motion: Motion, wheel: Wheel) {
        let place = motion.place();
        let Some(id) = self.hit(place).or_else(|| self.hit_bar(place)) else {
            return;
        };
        self.pace.input(Instant::now());
        self.glide = None;
        let settings = self.runner.settings();
        let alternate = settings.alternate_scrolling;
        if settings.wheel_zoom && motion.held.contains(Modifiers::CONTROL) {
            let steps = self.terminals.get_mut(&id).map_or(0, |terminal| {
                let place = terminal.place;
                terminal.pane.wheel_zoom(&place, wheel.parts())
            });
            if steps != 0 {
                self.runner.update(|app| app.zoom_terminal(id, steps));
            }
            return;
        }
        self.on(id, |terminal, at| {
            let point = terminal.inside(place);
            terminal.pane.wheel(at, wheel.parts(), point, alternate)
        });
    }

    /// Fingers left the touchpad while they moved by `speed` pixels a second, up for positive ones: the
    /// history scrolls on and slows down, for desktops whose other programs do that.
    pub fn flung(&mut self, motion: Motion, speed: f64) {
        let place = motion.place();
        let alternate = self.runner.settings().alternate_scrolling;
        let zooms = self.runner.settings().wheel_zoom && motion.held.contains(Modifiers::CONTROL);
        self.glide = None;
        let Some(id) = self.hit(place).or_else(|| self.hit_bar(place)).filter(|_| !zooms) else {
            return;
        };
        if self.act(id, |pane, at| pane.wheel_scrolls(at, alternate)) {
            self.glide = Some(Glide {
                id,
                speed,
                rest: 0.0,
                last: Instant::now(),
            });
        }
    }

    /// Fingers are on the touchpad again, which holds the history.
    pub fn touched_pad(&mut self) {
        self.glide = None;
    }

    /// Scrolls on by as much as the history moved since the last time.
    pub(super) fn glide(&mut self, now: Instant) {
        let Some(mut glide) = self.glide.take() else {
            return;
        };
        let height = match self.terminals.get(&glide.id) {
            Some(terminal) if terminal.shown && terminal.place.cell_height > 0.0 => terminal.place.cell_height,
            _ => return,
        };
        let lines = glide.advance(now, height);
        if lines != 0 && !self.scroll(glide.id, |pane, at| pane.scroll(at, lines)) {
            // At the end of the history.
            return;
        }
        self.glide = glide.goes_on(height).then_some(glide);
    }

    /// The menu of the terminal at a place of the surface, with the `signals` that programs of the
    /// platform understand; see [`menus::terminal_menu`].
    pub fn menu(&mut self, place: (f64, f64), signals: &[Signal]) -> serde_json::Value {
        let states = self.runner.action_states();
        let (mut link, mut can_copy, mut mouse_taken) = (String::new(), false, false);
        if let Some(id) = self.hit(place) {
            self.on(id, |terminal, at| {
                let point = terminal.inside(place);
                can_copy = terminal.pane.has_selection(at);
                mouse_taken = terminal.pane.mouse_taken(at);
                link = terminal.pane.link(at, point, true).map_or_default(|link| link.target);
                Vec::new()
            });
        }
        let terminal = MenuTerminal {
            link: &link,
            can_copy,
            mouse_taken,
            signals,
        };
        menus::terminal_menu(&terminal, &states)
    }
}

impl<T: Toolkit> super::Terminal<T> {
    /// The place of the text on the surface.
    pub(super) fn text(&self) -> Rect {
        Rect {
            x: self.corner.0,
            y: self.corner.1,
            width: self.place.width,
            height: self.place.height,
        }
    }

    /// The place of the scrollbar.
    pub(super) fn bar(&self, left: bool) -> Rect {
        let width = terminal::scrollbar_space();
        let text = self.text();
        Rect {
            x: if left { text.x - width } else { text.x + text.width },
            width,
            ..text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_flung_gets_slower_and_ends() {
        let start = Instant::now();
        let mut glide = Glide {
            id: TerminalId::default(),
            speed: -1600.0,
            rest: 0.0,
            last: start,
        };
        let mut moved = Vec::new();
        for step in 1..500 {
            moved.push(glide.advance(start + Duration::from_millis(16) * step, 20.0));
            if !glide.goes_on(20.0) {
                break;
            }
        }
        // 1600 pixels a second come to 400 in the end, whatever the time between the frames.
        assert!((-20..=-19).contains(&moved.iter().sum::<i32>()), "{moved:?}");
        assert!(moved.len() < 100, "ends after {} frames", moved.len());
        let half = |part: &[i32]| part.iter().sum::<i32>();
        let (first, second) = moved.split_at(moved.len() / 2);
        assert!(half(first) < 2 * half(second), "{moved:?}");
    }

    #[test]
    fn clicks_count_to_three_at_one_place() {
        let soon = Duration::from_millis(400);
        let start = Instant::now();
        let mut clicks = Clicks::default();
        let mut click =
            |milliseconds, place, button| clicks.add(start + Duration::from_millis(milliseconds), place, button, soon);
        let left = MouseButton::Left;
        assert_eq!(click(0, (10.0, 10.0), left), 1);
        assert_eq!(click(100, (12.0, 9.0), left), 2);
        assert_eq!(click(200, (12.0, 9.0), left), 3);
        assert_eq!(click(300, (12.0, 9.0), left), 1, "a fourth one starts again");
        assert_eq!(click(400, (12.0, 9.0), MouseButton::Right), 1, "another button");
        assert_eq!(click(500, (12.0, 9.0), left), 1);
        assert_eq!(click(600, (17.0, 9.0), left), 1, "another place");
        assert_eq!(click(1000, (17.0, 9.0), left), 1, "too late");
    }
}
