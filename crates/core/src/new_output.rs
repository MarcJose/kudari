// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What came on the screen of a terminal since a screen reader last heard of it, to announce
//! new output as it comes.
//!
//! The terminal remembers where its cursor was when it last announced, and the text before
//! that place. Output pushes lines up, and into the history, but never down: after it, the
//! place is found again by its text, from where it was upward. What lies between it and the
//! cursor now is new. A line that is another one than before, as after a letter was deleted or
//! for a progress that writes over itself, is found by the lines before it, and is new from
//! where it differs. What is on the line of the cursor waits while the user types there, as
//! a screen reader says the keys itself; the lines that a command ends are new all the same.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};

/// The lines before the place heard last that find it again, with its own.
const ANCHOR_LINES: i32 = 3;
/// How far up the place heard last is looked for: output beyond it is announced from the top
/// of the screen.
const SEARCH_LINES: i32 = 2000;
/// The most characters announced at once, the last of the output: a screen reader would read
/// a flood of output for minutes.
const MOST_CHARACTERS: usize = 2000;

/// Where the cursor was when the terminal announced last.
#[derive(Debug, Default)]
pub struct NewOutput {
    heard: Option<Heard>,
}

#[derive(Debug)]
struct Heard {
    /// The line of the grid, negative in the history.
    line: i32,
    column: usize,
    /// The text of the lines before it, oldest first, and of its own line up to `column`.
    anchor: Vec<String>,
    /// The line of the grid where its own line begins, which may have wrapped.
    begins: i32,
    /// The text of the lines before that, oldest first.
    before: Vec<String>,
    /// The text from there to the cursor, with its blanks.
    own: String,
    /// The columns and lines of the screen: a new size wraps the lines anew.
    size: (usize, usize),
}

impl NewOutput {
    /// The text that came since the last call, or `None` where there is none to say; `typed`
    /// tells that the user typed since then. The first call, and one after a program left
    /// the alternate screen, only note where the cursor is.
    pub fn take<T>(&mut self, term: &Term<T>, typed: bool) -> Option<String> {
        // A program of the full screen, as an editor, redraws it in place of adding output;
        // a screen reader reads it with its own commands.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            self.heard = None;
            return None;
        }
        let cursor = term.grid().cursor.point;
        let heard = self.heard.replace(Heard::at(term, cursor))?;
        if heard.size != (term.columns(), term.screen_lines()) {
            return None;
        }
        // Where the place is gone, cleared or pushed further up than it is looked for, the
        // output starts at the top of the screen.
        let place = heard.find(term, cursor.line.0).map(|line| (line, heard.column));
        let place = place.or_else(|| heard.find_changed(term, cursor.line.0, typed));
        let (start, column) = place.unwrap_or((0, 0));
        let mut text = String::new();
        for line in start..=cursor.line.0 {
            let from = if line == start { column } else { 0 };
            if line == cursor.line.0 && typed {
                break;
            }
            // A line that goes on in the next keeps its blanks at the end, between two words.
            let wraps = wraps(term, line);
            text.push_str(&cells_text(term, Line(line), from, term.columns(), wraps));
            if line < cursor.line.0 && !wraps {
                text.push('\n');
            }
        }
        let text = text.trim_matches('\n');
        if text.trim().is_empty() {
            return None;
        }
        Some(last_characters(text, MOST_CHARACTERS))
    }
}

impl Heard {
    fn at<T>(term: &Term<T>, cursor: Point) -> Self {
        let top = -(term.grid().history_size() as i32);
        let line = cursor.line.0;
        // After the last letter of a line, the cursor is still on it.
        let column = cursor.column.0 + usize::from(term.grid().cursor.input_needs_wrap);
        let anchor = ((line - ANCHOR_LINES + 1).max(top)..=line)
            .map(|each| {
                let end = if each == line { column } else { term.columns() };
                row_text(term, Line(each), 0, end)
            })
            .collect();
        let begins = (top..line).rev().take_while(|&each| wraps(term, each)).last();
        let begins = begins.unwrap_or(line);
        let before = (begins - ANCHOR_LINES + 1).max(top)..begins;
        let own = (begins..=line).map(|each| {
            let end = if each == line { column } else { term.columns() };
            cells_text(term, Line(each), 0, end, true)
        });
        Self {
            line,
            column,
            anchor,
            begins,
            before: before
                .map(|each| row_text(term, Line(each), 0, term.columns()))
                .collect(),
            own: own.collect(),
            size: (term.columns(), term.screen_lines()),
        }
    }

    /// The line where the place is now: the first from where it was, up to the cursor, and
    /// upward, with the text it had.
    fn find<T>(&self, term: &Term<T>, cursor: i32) -> Option<i32> {
        let top = -(term.grid().history_size() as i32);
        let first = self.line.min(cursor);
        let count = self.anchor.len() as i32;
        (top.max(first - SEARCH_LINES)..=first).rev().find(|&line| {
            line - count + 1 >= top
                && self.anchor.iter().enumerate().all(|(index, text)| {
                    let each = line - count + 1 + index as i32;
                    let end = if each == line { self.column } else { term.columns() };
                    row_text(term, Line(each), 0, end) == *text
                })
        })
    }

    /// The place where its own line is another one now, found by the lines before it. What the
    /// user typed ends there. Output says the word that changed as a whole.
    fn find_changed<T>(&self, term: &Term<T>, cursor: i32, typed: bool) -> Option<(i32, usize)> {
        let top = -(term.grid().history_size() as i32);
        let first = self.begins.min(cursor);
        let count = self.before.len() as i32;
        // Without a text before it, it can only be where it was.
        let moves = self.before.iter().any(|text| !text.is_empty());
        let highest = if moves { first - SEARCH_LINES } else { self.begins };
        let begins = (top.max(highest)..=first).rev().find(|&line| {
            line - count >= top
                && (line - count..line)
                    .zip(&self.before)
                    .all(|(each, text)| row_text(term, Line(each), 0, term.columns()) == *text)
        })?;
        let (line, mut column) = self.differs(term, begins, cursor);
        let blank = |column: usize| cells_text(term, Line(line), column, column + 1, false).is_empty();
        while !typed && column > 0 && !blank(column - 1) {
            column -= 1;
        }
        Some((line, column))
    }

    /// The first cell from the line `begins` on with another text than its own line had.
    fn differs<T>(&self, term: &Term<T>, begins: i32, cursor: i32) -> (i32, usize) {
        let mut rest = self.own.as_str();
        for line in begins..=cursor {
            for column in 0..term.columns() {
                match rest.strip_prefix(&cells_text(term, Line(line), column, column + 1, true)) {
                    Some(after) => rest = after,
                    None => return (line, column),
                }
            }
            if !wraps(term, line) {
                return (line, term.columns());
            }
        }
        (cursor, term.columns())
    }
}

/// Whether a line goes on in the next.
fn wraps<T>(term: &Term<T>, line: i32) -> bool {
    let last = &term.grid()[Line(line)][Column(term.columns() - 1)];
    last.flags.contains(Flags::WRAPLINE)
}

/// The text of the cells `from..to` of a line, without the blanks at its end.
fn row_text<T>(term: &Term<T>, line: Line, from: usize, to: usize) -> String {
    cells_text(term, line, from, to, false)
}

/// The text of the cells `from..to` of a line, with the blanks at its end where `blanks`.
fn cells_text<T>(term: &Term<T>, line: Line, from: usize, to: usize, blanks: bool) -> String {
    let row = &term.grid()[line];
    let mut text = String::new();
    for column in from..to.min(term.columns()) {
        let cell = &row[Column(column)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) || cell.c == '\0' {
            text.push(' ');
        } else {
            text.push(cell.c);
        }
        text.extend(cell.zerowidth().unwrap_or_default());
    }
    if !blanks {
        text.truncate(text.trim_end_matches(' ').len());
    }
    text
}

/// The last `most` characters of `text`, from the start of a line where one starts among them.
fn last_characters(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_string();
    }
    let (cut, _) = text.char_indices().nth(count - most).unwrap_or((0, ' '));
    let rest = &text[cut..];
    rest.find('\n').map_or(rest, |line| &rest[line + 1..]).to_string()
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    /// A terminal of 20 columns and 5 lines with a history of `history` lines.
    struct Terminal {
        term: Term<VoidListener>,
        parser: Processor<StdSyncHandler>,
        output: NewOutput,
    }

    impl Terminal {
        fn new(history: usize) -> Self {
            let size = alacritty_terminal::term::test::TermSize::new(20, 5);
            let config = alacritty_terminal::term::Config {
                scrolling_history: history,
                ..Default::default()
            };
            let mut terminal = Self {
                term: Term::new(config, &size, VoidListener),
                parser: Processor::new(),
                output: NewOutput::default(),
            };
            terminal.write("sh$ ");
            assert_eq!(terminal.take(false), None);
            terminal
        }

        fn write(&mut self, output: &str) {
            self.parser.advance(&mut self.term, output.as_bytes());
        }

        fn take(&mut self, typed: bool) -> Option<String> {
            self.output.take(&self.term, typed)
        }

        /// Types `command` at the prompt, as its echo comes key by key, and runs it with
        /// `output`, which ends with the next prompt.
        fn run(&mut self, command: &str, output: &str) -> Option<String> {
            for character in command.chars() {
                self.write(&character.to_string());
                assert_eq!(self.take(true), None, "the echo of {character:?}");
            }
            self.write("\r\n");
            self.write(output);
            self.take(true)
        }
    }

    #[test]
    fn the_output_of_a_command_is_new_and_its_echo_is_not() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
        assert_eq!(terminal.run("ls", "one\r\ntwo\r\nsh$ "), Some("one\ntwo".to_string()));
        assert_eq!(terminal.take(false), None, "nothing came since");
    }

    #[test]
    fn output_on_the_line_of_the_cursor_is_new_while_nobody_types() {
        let mut terminal = Terminal::new(100);
        terminal.write("\r\nPassword: ");
        assert_eq!(terminal.take(false), Some("Password:".to_string()));
        terminal.write("Continue? [y/N] ");
        assert_eq!(terminal.take(false), Some("Continue? [y/N]".to_string()));
    }

    #[test]
    fn output_that_scrolled_into_the_history_is_new_all_of_it() {
        let mut terminal = Terminal::new(1000);
        let lines: Vec<String> = (1..=50).map(|line| format!("line {line}")).collect();
        let output = format!("{}\r\nsh$ ", lines.join("\r\n"));
        assert_eq!(terminal.run("seq", &output), Some(lines.join("\n")));
    }

    #[test]
    fn output_beyond_the_history_is_new_from_the_top_of_the_screen() {
        let mut terminal = Terminal::new(10);
        let lines: Vec<String> = (1..=50).map(|line| format!("line {line}")).collect();
        let output = format!("{}\r\nsh$ ", lines.join("\r\n"));
        assert_eq!(terminal.run("seq", &output), Some(lines[46..].join("\n")));
    }

    #[test]
    fn lines_alike_are_new_each_of_them() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("yes", "y\r\ny\r\ny\r\nsh$ "), Some("y\ny\ny".to_string()));
        assert_eq!(terminal.run("yes", "y\r\ny\r\nsh$ "), Some("y\ny".to_string()));
    }

    #[test]
    fn a_line_that_wraps_is_one_line_with_its_wide_characters_once() {
        let mut terminal = Terminal::new(100);
        let long = "ab日本cd".repeat(4);
        assert_eq!(terminal.run("cat", &format!("{long}\r\nsh$ ")), Some(long));
    }

    #[test]
    fn a_deleted_letter_says_nothing_of_the_screen() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
        assert_eq!(
            terminal.run("abc\x08 \x08", "ab: not found\r\nsh$ "),
            Some("ab: not found".to_string())
        );
        // Another command from the history, in place of what was there.
        for line in ["ls", "\x08\x08cat it", "\r\x1b[Ksh$ yes"] {
            terminal.write(line);
            assert_eq!(terminal.take(true), None, "{line:?}");
        }
        terminal.write("\r\ny\r\ny\r\ny\r\ny\r\nsh$ ");
        assert_eq!(
            terminal.take(true),
            Some("y\ny\ny\ny".to_string()),
            "it scrolled as well"
        );
        // Deleted and run before the reader heard of it.
        terminal.write("ls -");
        assert_eq!(terminal.take(true), None);
        terminal.write("\x08 \x08\x08 \x08\r\none\r\nsh$ ");
        assert_eq!(terminal.take(true), Some("one".to_string()));
    }

    #[test]
    fn a_command_that_wraps_says_nothing_of_the_screen_as_it_gets_shorter() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
        for character in "a command of two lines".chars() {
            terminal.write(&character.to_string());
            assert_eq!(terminal.take(true), None);
        }
        terminal.write("\x1b[A\x1b[10G\x1b[J");
        assert_eq!(terminal.take(true), None, "on the first line again");
        terminal.write("\r\nout\r\nsh$ ");
        assert_eq!(terminal.take(true), Some("out".to_string()));
    }

    #[test]
    fn a_line_that_a_program_writes_anew_is_new_from_the_word_that_changed() {
        let mut terminal = Terminal::new(100);
        terminal.write("\r\none\r\ntwo\r\nDone 10% now");
        assert_eq!(terminal.take(false), Some("one\ntwo\nDone 10% now".to_string()));
        terminal.write("\rDone 15% now");
        assert_eq!(terminal.take(false), Some("15% now".to_string()));
        terminal.write("\rDone 20% now\r\nready\r\nsh$ ");
        assert_eq!(terminal.take(false), Some("20% now\nready\nsh$".to_string()));
    }

    #[test]
    fn a_cleared_screen_says_nothing_of_what_was_there() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("clear", "\x1b[H\x1b[2J\x1b[3Jsh$ "), None);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
    }

    #[test]
    fn a_program_of_the_full_screen_is_not_announced_nor_what_it_leaves() {
        let mut terminal = Terminal::new(100);
        assert_eq!(terminal.run("vim", "\x1b[?1049h\x1b[Hfile"), None);
        terminal.write("more of it");
        assert_eq!(terminal.take(false), None);
        terminal.write("\x1b[?1049lsh$ ");
        assert_eq!(terminal.take(false), None);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
    }

    #[test]
    fn a_new_size_says_nothing_of_the_lines_it_wraps_anew() {
        let mut terminal = Terminal::new(100);
        assert_eq!(
            terminal.run("cat", "a line long enough to wrap\r\nsh$ "),
            Some("a line long enough to wrap".to_string())
        );
        terminal
            .term
            .resize(alacritty_terminal::term::test::TermSize::new(12, 5));
        assert_eq!(terminal.take(false), None);
        assert_eq!(terminal.run("echo hi", "hi\r\nsh$ "), Some("hi".to_string()));
    }

    #[test]
    fn a_flood_of_output_is_cut_to_its_last_lines() {
        let mut terminal = Terminal::new(10_000);
        let lines: Vec<String> = (1..=1000).map(|line| format!("line {line}")).collect();
        let output = format!("{}\r\nsh$ ", lines.join("\r\n"));
        let said = terminal.run("seq", &output).unwrap();
        assert!(said.chars().count() <= MOST_CHARACTERS);
        assert!(said.starts_with("line "), "starts with a whole line: {:?}", &said[..20]);
        assert!(said.ends_with("line 1000"));
    }
}
