// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What a screen reader gets of the terminals on a [`crate::surface::Surface`]: the text of the one
//! with the keyboard, and its output as it comes.

use std::time::{Duration, Instant};

use crate::render::Rect;
use crate::screen_text::ScreenText;
use crate::sessions::TerminalId;

/// Output is said once it pauses for so long.
const PAUSE: Duration = Duration::from_millis(150);
/// But after so long, even if it goes on.
const LONGEST: Duration = Duration::from_secs(1);

/// A place in the text: the line on the screen and the character in it.
pub type Place = (usize, usize);

/// The text of a terminal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// The lines on the screen, without the blanks at their ends.
    pub lines: Vec<String>,
    /// The column of each character of each line, and last of its end.
    pub columns: Vec<Vec<usize>>,
    /// Where the cursor is, if the view shows it.
    pub cursor: Option<Place>,
    /// Where the selection begins and ends.
    pub selection: Option<(Place, Place)>,
    /// The corner of the first cell on the surface, the size of a cell, and that of all of them.
    pub corner: (f64, f64),
    pub cell: (f64, f64),
    pub size: (f64, f64),
    /// The user typed since the last output that was said. What comes on the line of the cursor is
    /// an echo, and not said with the output.
    pub typed: bool,
}

impl Reading {
    /// Reads the screen, with the offsets that it gives for the cursor and the selection.
    #[must_use]
    pub fn new(screen: &ScreenText, cursor: Option<usize>, selection: Option<(usize, usize)>) -> Self {
        let lines: Vec<_> = screen.text().split('\n').map(str::to_owned).collect();
        let place = |offset| place(&lines, offset);
        Self {
            cursor: cursor.map(place),
            selection: selection.map(|(start, end)| (place(start), place(end))),
            columns: (0..lines.len()).map(|line| screen.columns(line)).collect(),
            lines,
            ..Self::default()
        }
    }

    /// The line of the cursor reaches up to it, at this column. The blanks after a prompt are text
    /// then, and what the user types comes after them.
    #[must_use]
    pub fn up_to(mut self, column: usize) -> Self {
        let line = self.cursor.map(|(line, _)| line);
        let texts = line.and_then(|line| self.lines.get_mut(line).zip(self.columns.get_mut(line)));
        if let Some((text, columns)) = texts {
            while let Some(end) = columns.last().copied().filter(|end| *end < column) {
                text.push(' ');
                columns.push(end + 1);
                self.cursor = self.cursor.map(|(line, character)| (line, character + 1));
            }
        }
        self
    }
}

/// A part of the text that a screen reader asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    /// With the blanks after it.
    Word,
    /// With the line break at its end.
    Line,
}

/// What an echo changed: at `start`, `removed` characters went and `inserted` came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// The lines as one text, with a line break between them. Its offsets count characters.
impl Reading {
    /// All lines.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// The characters from `start` to `end`, or to where the text ends.
    #[must_use]
    pub fn slice(&self, start: usize, end: usize) -> String {
        let text = self.text();
        text.chars().take(end).skip(start).collect()
    }

    /// How many characters of [`Self::text`] lie before this place.
    #[must_use]
    pub fn offset(&self, (line, character): Place) -> usize {
        let before = self.lines.iter().take(line);
        before.map(|line| line.chars().count() + 1).sum::<usize>() + character
    }

    /// The place at an offset, the last one if the text ends before.
    #[must_use]
    pub fn place(&self, offset: usize) -> Place {
        let mut rest = offset;
        for (number, line) in self.lines.iter().enumerate() {
            let length = line.chars().count();
            if rest <= length || number + 1 == self.lines.len() {
                return (number, rest.min(length));
            }
            rest -= length + 1;
        }
        (0, 0)
    }

    /// Where the unit at an offset begins and ends.
    #[must_use]
    pub fn unit(&self, offset: usize, unit: Unit) -> (usize, usize) {
        let (line, character) = self.place(offset);
        let start = self.offset((line, 0));
        let letters: Vec<_> = self.lines.get(line).map_or_default(|line| line.chars().collect());
        let breaks = usize::from(line + 1 < self.lines.len());
        let end = letters.len() + breaks;
        let (from, to) = match unit {
            Unit::Character => (character, (character + 1).min(end)),
            Unit::Line => (0, end),
            Unit::Word => {
                let blank = |at: usize| letters.get(at).is_none_or(|letter| letter.is_whitespace());
                let begins = |at: &usize| *at == 0 || (blank(*at - 1) && !blank(*at));
                let from = (0..=character).rev().find(begins).unwrap_or(0);
                let to = (character + 1..letters.len()).find(begins).unwrap_or(end);
                (from, to)
            }
        };
        (start + from, start + to)
    }

    /// The cells of the characters from `start` to `end`, on the surface. Those of more than one
    /// line have the width of the terminal.
    #[must_use]
    pub fn area(&self, start: usize, end: usize) -> Rect {
        let (first, last) = (self.place(start), self.place(end.max(start)));
        let column = |(line, character): Place| {
            let columns = self.columns.get(line).map_or_default(Vec::as_slice);
            columns
                .get(character)
                .or(columns.last())
                .map_or(0.0, |column| *column as f64)
        };
        let (width, height) = self.cell;
        let (left, right) = if first.0 == last.0 {
            (column(first) * width, column(last) * width)
        } else {
            (0.0, self.size.0)
        };
        Rect {
            x: self.corner.0 + left,
            y: self.corner.1 + first.0 as f64 * height,
            // The place of a cursor after the text has a width as well.
            width: (right - left).max(width),
            height: (last.0 - first.0 + 1) as f64 * height,
        }
    }

    /// The offset of the character at a point of the surface.
    #[must_use]
    pub fn at(&self, (x, y): (f64, f64)) -> usize {
        let (width, height) = self.cell;
        let line = ((y - self.corner.1) / height).max(0.0) as usize;
        let line = line.min(self.lines.len().saturating_sub(1));
        let column = ((x - self.corner.0) / width).max(0.0) as usize;
        let columns = self.columns.get(line).map_or_default(Vec::as_slice);
        // The last one that begins there or before it. The last column is the end of the line.
        let character = columns.partition_point(|start| *start <= column).saturating_sub(1);
        self.offset((line, character))
    }

    /// The echo of a key, if that is all that is new since `before`: the user typed, and only the
    /// line of the cursor changed. A screen reader hears of it as a change of the text and says it
    /// with the key. It is told of no other change, as output is said on its own.
    #[must_use]
    pub fn echo(&self, before: &Self) -> Option<Change> {
        let ((line, _), (was, _)) = (self.cursor?, before.cursor?);
        if !self.typed || line != was || self.lines.len() != before.lines.len() {
            return None;
        }
        let mut pairs = self.lines.iter().zip(&before.lines).enumerate();
        if !pairs.all(|(number, (now, old))| number == line || now == old) {
            return None;
        }
        let (now, old) = (self.lines.get(line)?, before.lines.get(line)?);
        if now == old {
            return None;
        }
        let same = now.chars().zip(old.chars()).take_while(|(now, old)| now == old).count();
        let ends = now.chars().skip(same).collect::<Vec<_>>().into_iter().rev();
        let others = old.chars().skip(same).collect::<Vec<_>>().into_iter().rev();
        let end = ends.zip(others).take_while(|(now, old)| now == old).count();
        Some(Change {
            start: self.offset((line, same)),
            removed: old.chars().count() - same - end,
            inserted: now.chars().count() - same - end,
        })
    }
}

/// The place at an offset in UTF-16 units, as [`ScreenText`] counts.
fn place(lines: &[String], offset: usize) -> Place {
    let mut start = 0;
    for (index, line) in lines.iter().enumerate() {
        let mut at = start;
        for (character, letter) in line.chars().enumerate() {
            if at >= offset {
                return (index, character);
            }
            at += letter.len_utf16();
        }
        if at >= offset {
            return (index, line.chars().count());
        }
        // The line break.
        start = at + 1;
    }
    let last = lines.last().map_or(0, |line| line.chars().count());
    (lines.len().saturating_sub(1), last)
}

/// When to say the output.
#[derive(Debug, Default)]
pub(crate) struct Speech {
    listens: bool,
    /// The terminal whose output is heard, once the place from which on is known.
    heard: Option<TerminalId>,
    /// When the output began that nobody heard yet.
    since: Option<Instant>,
    due: Option<Instant>,
}

/// What to do for a terminal now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    Nothing,
    /// Only what comes from now on is new.
    FromNow(TerminalId),
    Output(TerminalId),
}

impl Speech {
    pub fn listen(&mut self, listens: bool) {
        *self = Self {
            listens,
            ..Self::default()
        };
    }

    pub fn listens(&self) -> bool {
        self.listens
    }

    /// A terminal has output.
    pub fn output(&mut self, terminal: TerminalId, now: Instant) {
        if self.heard == Some(terminal) {
            let since = *self.since.get_or_insert(now);
            self.due = Some((now + PAUSE).min(since + LONGEST));
        }
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// What to say now that `terminal` has the keyboard, if one has.
    pub fn say(&mut self, terminal: Option<TerminalId>, now: Instant) -> Say {
        let terminal = terminal.filter(|_| self.listens);
        if self.heard != terminal {
            (self.heard, self.since, self.due) = (terminal, None, None);
            return terminal.map_or(Say::Nothing, Say::FromNow);
        }
        match (terminal, self.due) {
            (Some(terminal), Some(due)) if due <= now => {
                (self.since, self.due) = (None, None);
                Say::Output(terminal)
            }
            _ => Say::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_become_places() {
        // The face takes two units, and the second line is empty.
        let lines = ["a😀b".to_owned(), String::new(), "cd".to_owned()];
        let places: Vec<_> = (0..=9).map(|offset| place(&lines, offset)).collect();
        assert_eq!(places[..5], [(0, 0), (0, 1), (0, 2), (0, 2), (0, 3)]);
        assert_eq!(places[5..], [(1, 0), (2, 0), (2, 1), (2, 2), (2, 2)]);
        assert_eq!(place(&[], 3), (0, 0));
    }

    /// Lines whose cells are 10 by 20 and begin at 4, 2. The ü takes two columns, as a wide one does.
    fn reading(lines: &[&str], cursor: Place) -> Reading {
        let columns = |line: &&str| {
            let widths = line.chars().map(|letter| 1 + usize::from(letter == 'ü'));
            let mut all = vec![0];
            all.extend(widths.scan(0, |at, width| {
                *at += width;
                Some(*at)
            }));
            all
        };
        Reading {
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            columns: lines.iter().map(columns).collect(),
            cursor: Some(cursor),
            selection: None,
            corner: (4.0, 2.0),
            cell: (10.0, 20.0),
            size: (200.0, 60.0),
            typed: true,
        }
    }

    #[test]
    fn the_blanks_before_the_cursor_are_text() {
        let page = reading(&["one", "ü$"], (1, 2)).up_to(5);
        assert_eq!((page.lines[1].as_str(), page.cursor), ("ü$  ", Some((1, 4))));
        assert_eq!(page.columns[1], [0, 2, 3, 4, 5]);
        assert_eq!((page.lines[0].as_str(), page.columns[0].len()), ("one", 4));
        assert_eq!(page.clone().up_to(2), page, "it is longer already");
        let hidden = Reading {
            cursor: None,
            ..reading(&["$"], (0, 0))
        };
        assert_eq!(hidden.clone().up_to(5), hidden);
    }

    #[test]
    fn units_have_their_blanks_and_breaks() {
        let page = reading(&["für  x", "", "end"], (0, 0));
        assert_eq!(page.text(), "für  x\n\nend");
        for offset in 0..=11 {
            assert_eq!(page.offset(page.place(offset)), offset);
        }
        assert_eq!(page.place(99), (2, 3));
        assert_eq!(Reading::default().place(3), (0, 0));
        let unit = |offset, unit| {
            let (start, end) = page.unit(offset, unit);
            page.slice(start, end)
        };
        assert_eq!([0, 1, 6].map(|at| unit(at, Unit::Character)), ["f", "ü", "\n"]);
        assert_eq!(unit(11, Unit::Character), "", "after the text");
        assert_eq!(
            [0, 4, 5, 6].map(|at| unit(at, Unit::Word)),
            ["für  ", "für  ", "x\n", "x\n"]
        );
        assert_eq!(
            [2, 7, 9, 11].map(|at| unit(at, Unit::Line)),
            ["für  x\n", "\n", "end", "end"]
        );
        assert_eq!(page.slice(8, usize::MAX), "end");
    }

    #[test]
    fn characters_have_places_and_points_have_characters() {
        let page = reading(&["für  x", "", "end"], (0, 0));
        let area = |start, end| {
            let Rect { x, y, width, height } = page.area(start, end);
            [x, y, width, height]
        };
        assert_eq!(area(1, 2), [14.0, 2.0, 20.0, 20.0], "a wide one");
        assert_eq!(area(2, 4), [34.0, 2.0, 20.0, 20.0]);
        assert_eq!(area(11, 11), [34.0, 42.0, 10.0, 20.0], "the cursor at the end");
        assert_eq!(area(2, 9), [4.0, 2.0, 200.0, 60.0], "over some lines");
        let points = [
            (5.0, 3.0),
            (30.0, 3.0),
            (35.0, 21.0),
            (150.0, 3.0),
            (90.0, 30.0),
            (0.0, 500.0),
        ];
        assert_eq!(points.map(|point| page.at(point)), [0, 1, 2, 6, 7, 8]);
        assert_eq!(Reading::default().at((5.0, 5.0)), 0);
    }

    #[test]
    fn only_what_the_user_typed_is_an_echo() {
        let before = reading(&["one", "$ ab"], (1, 4));
        let echo = |lines: &[&str], cursor| reading(lines, cursor).echo(&before);
        let change = |start, removed, inserted| {
            Some(Change {
                start,
                removed,
                inserted,
            })
        };
        assert_eq!(echo(&["one", "$ abc"], (1, 5)), change(8, 0, 1));
        assert_eq!(echo(&["one", "$ a"], (1, 3)), change(7, 1, 0));
        assert_eq!(echo(&["one", "$ xab"], (1, 3)), change(6, 0, 1), "in the middle");
        assert_eq!(
            echo(&["one", "$ abb"], (1, 5)),
            change(8, 0, 1),
            "the same letter again"
        );
        assert_eq!(echo(&["one", "$ ab"], (1, 3)), None, "the cursor moved");
        assert_eq!(echo(&["$ ab", "two"], (1, 3)), None, "it scrolled");
        assert_eq!(echo(&["one", "$ ab", "x"], (1, 4)), None, "another size");
        assert_eq!(echo(&["$ abc", "x"], (0, 5)), None, "another line");
        let silent = Reading {
            typed: false,
            ..reading(&["one", "$ abc"], (1, 5))
        };
        assert_eq!(silent.echo(&before), None, "output");
    }

    #[test]
    fn output_is_said_in_a_pause() {
        let now = Instant::now();
        let after = |millis| now + Duration::from_millis(millis);
        let mut speech = Speech::default();
        assert_eq!(speech.say(Some(1), now), Say::Nothing, "nobody listens");
        speech.listen(true);
        assert_eq!(speech.say(Some(1), now), Say::FromNow(1));
        speech.output(2, now);
        assert_eq!(speech.due(), None, "of another terminal");
        speech.output(1, now);
        speech.output(1, after(100));
        assert_eq!(speech.say(Some(1), after(200)), Say::Nothing, "it goes on");
        assert_eq!(speech.due(), Some(after(250)));
        assert_eq!(speech.say(Some(1), after(250)), Say::Output(1));
        assert_eq!((speech.due(), speech.say(Some(1), after(900))), (None, Say::Nothing));
        for millis in (1000..3000).step_by(100) {
            speech.output(1, after(millis));
        }
        assert_eq!(speech.due(), Some(after(2000)), "it does not stop");
        assert_eq!(speech.say(Some(2), after(2000)), Say::FromNow(2), "of no use any more");
        assert_eq!(speech.say(None, after(2100)), Say::Nothing);
        assert_eq!(speech.say(Some(2), after(2200)), Say::FromNow(2), "back at the window");
    }
}
