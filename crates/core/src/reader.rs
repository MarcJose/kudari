// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What a screen reader gets of the terminals on a [`crate::surface::Surface`]: the text of the one
//! with the keyboard, and its output as it comes.

use std::time::{Duration, Instant};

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
