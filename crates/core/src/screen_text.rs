// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The lines on the screen of a terminal as text for screen readers, which count in the
//! UTF-16 units of a `QString`: a line of text for each line of cells, without the blanks at
//! its end, and where each cell lies in that text.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

/// The text of the lines on the screen, as the view shows them, scrolled or not.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScreenText {
    text: String,
    /// For each line, the offset of each cell in the text and, last, of the end of the line,
    /// before its line break. The second half of a wide character has the offset of the first.
    cells: Vec<Vec<usize>>,
    /// How many UTF-16 units the text has.
    length: usize,
}

impl ScreenText {
    #[must_use]
    pub fn new<T>(term: &Term<T>) -> Self {
        let offset = term.grid().display_offset() as i32;
        let columns = term.columns();
        let mut screen = Self::default();
        for line in 0..term.screen_lines() {
            if line > 0 {
                screen.text.push('\n');
                screen.length += 1;
            }
            let row = &term.grid()[Line(line as i32 - offset)];
            let mut offsets = Vec::with_capacity(columns + 1);
            // The text of the line, and its length without the blanks at the end.
            let start = screen.text.len();
            let mut kept = (start, screen.length);
            for column in 0..columns {
                let cell = &row[Column(column)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    offsets.push(offsets.last().copied().unwrap_or(screen.length));
                    continue;
                }
                offsets.push(screen.length);
                // The blank at the end of a line before a wide character that went on to the
                // next one, and cells nothing was written to, show as blanks.
                let character = if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) || cell.c == '\0' {
                    ' '
                } else {
                    cell.c
                };
                screen.push(character);
                for &mark in cell.zerowidth().unwrap_or_default() {
                    screen.push(mark);
                }
                if character != ' ' || cell.zerowidth().is_some() {
                    kept = (screen.text.len(), screen.length);
                }
            }
            screen.text.truncate(kept.0);
            screen.length = kept.1;
            for cell in &mut offsets {
                *cell = (*cell).min(screen.length);
            }
            offsets.push(screen.length);
            screen.cells.push(offsets);
        }
        screen
    }

    fn push(&mut self, character: char) {
        self.text.push(character);
        self.length += character.len_utf16();
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The length of the text in UTF-16 units.
    #[must_use]
    pub fn len(&self) -> usize {
        self.length
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// The offset of the cell at `column` of the line `line` on the screen; past the text of
    /// the line, its end.
    #[must_use]
    pub fn offset(&self, line: usize, column: usize) -> usize {
        self.cells.get(line).map_or(self.length, |cells| {
            cells
                .get(column)
                .or_else(|| cells.last())
                .copied()
                .unwrap_or(self.length)
        })
    }

    /// The column of each character of a line, and last of its end. A mark has that of the character
    /// that it belongs to.
    #[must_use]
    pub fn columns(&self, line: usize) -> Vec<usize> {
        let cells = self.cells.get(line).map_or_default(Vec::as_slice);
        let text = self.text.split('\n').nth(line).unwrap_or_default();
        let mut at = cells.first().copied().unwrap_or(0);
        let (mut column, mut start) = (0, at);
        let mut columns = Vec::with_capacity(text.len() + 1);
        // After the last character comes the end of the line.
        for length in text.chars().map(char::len_utf16).chain([0]) {
            let next = cells.iter().enumerate().skip(column).find(|(_, cell)| **cell > start);
            if let Some((next, &cell)) = next.filter(|(_, cell)| **cell <= at) {
                (column, start) = (next, cell);
            }
            columns.push(column);
            at += length;
        }
        columns
    }

    /// The line and column on the screen of the cell at `offset`: of the character there, or,
    /// at the end of a line, of the first cell after its text.
    #[must_use]
    pub fn cell(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.length);
        // The last line that starts at or before the offset.
        let line = self
            .cells
            .partition_point(|cells| cells.first().is_some_and(|&start| start <= offset))
            .saturating_sub(1);
        let Some(cells) = self.cells.get(line) else {
            return (0, 0);
        };
        // The first of the cells at the last offset up to this one: a wide character, or the
        // blanks after the text.
        let last = cells.iter().rposition(|&cell| cell <= offset).unwrap_or(0);
        let value = cells.get(last).copied().unwrap_or(0);
        let column = cells.iter().position(|&cell| cell == value).unwrap_or(last);
        (line, column.min(cells.len().saturating_sub(2)))
    }

    /// The offset of the cursor, if it is on the screen of the view.
    #[must_use]
    pub fn cursor<T>(&self, term: &Term<T>) -> Option<usize> {
        let point = term.grid().cursor.point;
        self.visible_line(term, point.line)
            .map(|line| self.offset(line, point.column.0))
    }

    /// The selection as the offsets of its start and of its end, where it shows on the screen.
    #[must_use]
    pub fn selection<T>(&self, term: &Term<T>) -> Option<(usize, usize)> {
        let range = term.selection.as_ref()?.to_range(term)?;
        let offset = term.grid().display_offset() as i32;
        let top = Line(-offset);
        let bottom = Line(term.screen_lines() as i32 - 1 - offset);
        if range.end.line < top || range.start.line > bottom {
            return None;
        }
        let start = if range.start.line < top {
            Point::new(top, Column(0))
        } else {
            range.start
        };
        let end = if range.end.line > bottom {
            Point::new(bottom, term.last_column())
        } else {
            range.end
        };
        let first = self.offset(self.visible_line(term, start.line)?, start.column.0);
        let last = self.offset(self.visible_line(term, end.line)?, end.column.0 + 1);
        (first < last).then_some((first, last))
    }

    /// The line on the screen of a line of the grid, if the view shows it.
    fn visible_line<T>(&self, term: &Term<T>, line: Line) -> Option<usize> {
        let shown = line.0 + term.grid().display_offset() as i32;
        usize::try_from(shown).ok().filter(|&shown| shown < self.cells.len())
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::index::Side;
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    /// A terminal of 10 columns and 3 lines that got `output`.
    fn term_with(output: &str) -> Term<VoidListener> {
        let size = alacritty_terminal::term::test::TermSize::new(10, 3);
        let mut term = Term::new(alacritty_terminal::term::Config::default(), &size, VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut term, output.as_bytes());
        term
    }

    #[test]
    fn lines_lose_their_blanks_at_the_end() {
        let term = term_with("ls -l\r\n total 0 ");
        let screen = ScreenText::new(&term);
        assert_eq!(screen.text(), "ls -l\n total 0\n");
        assert_eq!(screen.len(), 15);
    }

    #[test]
    fn offsets_count_utf16_units_and_wide_characters_once() {
        // 😀 is two UTF-16 units and two cells; 日 two cells; e and its mark one cell.
        let term = term_with("a😀b日e\u{301}");
        let screen = ScreenText::new(&term);
        assert_eq!(screen.text(), "a😀b日e\u{301}\n\n");
        assert_eq!(screen.offset(0, 1), 1);
        assert_eq!(screen.offset(0, 2), 1, "the second half of the emoji");
        assert_eq!(screen.offset(0, 3), 3);
        assert_eq!(screen.offset(0, 4), 4);
        assert_eq!(screen.offset(0, 6), 5);
        assert_eq!(screen.offset(0, 7), 7, "past the text: its end");
        assert_eq!(screen.cell(3), (0, 3));
        assert_eq!(screen.cell(2), (0, 1), "inside the emoji: its cell");
        assert_eq!(screen.cell(7), (0, 7), "the end of the line: the cell after the text");
        assert_eq!(screen.cell(8), (1, 0));
    }

    #[test]
    fn each_character_has_its_column() {
        let term = term_with("a😀b日e\u{301}\r\n\r\n0123456789");
        let screen = ScreenText::new(&term);
        // The face and 日 take two columns, the mark none of its own, and the end comes last.
        assert_eq!(screen.columns(0), [0, 1, 3, 4, 6, 6, 7]);
        assert_eq!(screen.columns(1), [0]);
        assert_eq!(screen.columns(2), (0..=10).collect::<Vec<_>>());
        assert_eq!(ScreenText::new(&term_with("12345678日")).columns(0)[8..], [8, 10]);
    }

    #[test]
    fn every_offset_finds_its_cell_and_back() {
        let term = term_with("one 😀\r\n\r\n日本 three");
        let screen = ScreenText::new(&term);
        for offset in 0..=screen.len() {
            let (line, column) = screen.cell(offset);
            let back = screen.offset(line, column);
            assert!(back <= offset, "{offset} -> {line},{column} -> {back}");
        }
        for line in 0..3 {
            for column in 0..10 {
                let offset = screen.offset(line, column);
                assert_eq!(screen.cell(offset).0, line, "{line},{column}");
            }
        }
    }

    #[test]
    fn the_cursor_is_where_the_next_character_goes() {
        let term = term_with("$ echo\r\nhi\r\n$ ");
        let screen = ScreenText::new(&term);
        assert_eq!(screen.cursor(&term), Some(screen.offset(2, 2)));
        assert_eq!(&screen.text()[..screen.offset(2, 0)], "$ echo\nhi\n");
    }

    #[test]
    fn a_scrolled_view_shows_the_history_and_no_cursor() {
        let mut term = term_with("1\r\n2\r\n3\r\n4\r\n5");
        assert_eq!(ScreenText::new(&term).text(), "3\n4\n5");
        term.scroll_display(Scroll::Delta(2));
        let screen = ScreenText::new(&term);
        assert_eq!(screen.text(), "1\n2\n3");
        assert_eq!(screen.cursor(&term), None);
    }

    #[test]
    fn the_selection_is_cut_to_the_screen() {
        let mut term = term_with("1\r\n2\r\n3\r\nfour\r\n5");
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(-1), Column(0)), Side::Left);
        selection.update(Point::new(Line(1), Column(2)), Side::Right);
        term.selection = Some(selection);
        let screen = ScreenText::new(&term);
        assert_eq!(screen.text(), "3\nfour\n5");
        // From the top of the screen to the third cell of "four", the line in the middle.
        assert_eq!(screen.selection(&term), Some((0, 5)));
        term.selection = None;
        assert_eq!(screen.selection(&term), None);
    }
}
