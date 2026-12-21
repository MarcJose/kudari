// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! How the user works with a terminal beyond typing: the selection and the selection mode,
//! search, links and their numbers, scrolling, and the mouse. Positions are cells; the front
//! end turns pixels into cells and carries out the [`Effect`]s.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Flags, LineLength};
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vi_mode::ViMotion;
use alacritty_terminal::vte::ansi::Rgb;

use crate::colors;
use crate::input::{self, Key, Modifiers, MouseButton, MouseEvent};
use crate::keytab;
use crate::options::Options;

/// Something the front end does after the view handled an input, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Bytes the user typed. They return the view to the bottom of the scrollback first.
    Type(Vec<u8>),
    /// Bytes for the program that are no typing, such as mouse reports.
    Write(Vec<u8>),
    OpenLink(String),
    /// A link to open that may be a file, to look for without the lock of the terminal; see
    /// [`Look`].
    OpenLook(Look),
    /// Text for the clipboard.
    Copy(String),
    /// Text for the primary selection.
    CopyPrimary(String),
    /// Pastes the primary selection, or the clipboard.
    Paste {
        selection: bool,
    },
    /// Scrolls by lines, up for positive ones, and marks the lines that came in.
    Scroll(i32),
    /// The selection mode began or ended.
    SelectionMode(bool),
    /// The numbers of the links appear or go away.
    Hints(bool),
    /// The cursor, the matches or the scroll position may have changed.
    Refresh,
    /// Only what is painted changed, such as the selection.
    Repaint,
}

/// What the view needs to know about a terminal besides its grid.
pub struct Context<'a> {
    pub options: &'a Options,
    /// Whether the program in the terminal may see the mouse.
    pub tracks_mouse: bool,
    /// The working directory of the program, for links to files. It is only asked when a
    /// link is looked up, since finding it out takes system calls.
    pub directory: &'a dyn Fn() -> Option<PathBuf>,
}

/// What a front end knows of a pressed key beyond what it types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Physical {
    /// For a key in the row of digits, its number, which picks the link of that number
    /// whatever the key types: with Shift held for the numbers, the key of 1 types `!`, and
    /// on keyboards such as AZERTY it types `&` without Shift.
    pub digit: Option<u8>,
    /// The character of the key without the modifiers that change it, as `7` for
    /// Ctrl+Shift+7 on a German keyboard, which types `/`: its code in the kitty protocol.
    pub base: Option<char>,
}

/// A link under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    /// The first cell of the link.
    pub start: Point,
    /// How many cells it covers.
    pub cells: usize,
    /// For a link that a program set with OSC 8 to another address than its text shows, that
    /// address, made safe to show; see [`shown_target`].
    pub hint: Option<String>,
}

/// The state of one terminal's view.
#[derive(Default)]
pub struct View {
    search: Option<RegexSearch>,
    visible_matches: Vec<Match>,
    /// The left button went down on the text, and moving the mouse selects.
    selecting: bool,
    /// The button the program learned about, while it is held.
    pressed_button: Option<MouseButton>,
    /// The cell of the last motion report, so a program learns about each cell once.
    last_motion: Option<Point>,
    /// The links that the link numbers show, as [`hint_links`] found them.
    hints: Vec<(String, i32, i32)>,
    /// How far the wheel turned beyond the last whole step, in [`WHEEL_NOTCH`] units.
    wheel_rest: f64,
    /// The same for zooming with the wheel.
    zoom_rest: f64,
}

/// What one notch of a mouse wheel turns, in the eighths of a degree that Qt counts. A notch
/// scrolls three lines; wheels with a finer grid and touchpads send less, more often.
pub const WHEEL_NOTCH: f64 = 120.0;
/// Lines that one notch scrolls.
const NOTCH_LINES: f64 = 3.0;

/// The most matches a search looks at: a history of 100000 lines full of matches would take
/// long to go through, and more than this are of no use to anyone.
const MOST_MATCHES: usize = 100_000;

/// The matches of `regex` from `start` to `end`, in order, at most `most` of them.
///
/// The search of `alacritty_terminal` goes on after the end of a match. Where the last match
/// reaches past `end`, as one whose wide character wrapped from a line ending at `end` to the
/// next, that is past `end`; searching from there goes around the end of the grid and finds
/// the same match again, so its iterator of matches never ends and Kudari froze. This stops at
/// a match that reaches `end`, before a start past it, at a match before its start, which
/// means the search went around, and where the search would not move on.
fn matches_between<T>(term: &Term<T>, regex: &mut RegexSearch, start: Point, end: Point, most: usize) -> Vec<Match> {
    let end = search_end(term, end);
    let mut found = Vec::new();
    let mut point = start;
    while found.len() < most && point <= end {
        let Some(next) = term.regex_search_right(regex, point, end) else {
            break;
        };
        // A match of a wide character that wrapped starts on the spacer before it.
        let earliest = if point.column == Column(0) && after_wrap(term, point.line) {
            Point::new(Line(point.line.0 - 1), term.last_column())
        } else {
            point
        };
        if *next.start() < earliest {
            break;
        }
        let after = *next.end();
        found.push(next);
        let following = after.add(term, Boundary::None, 1);
        // A match of nothing ends before it starts: the next search would start where this one
        // did.
        if after >= end || following <= point {
            break;
        }
        point = following;
    }
    found
}

/// The text from `start` to `end`, as `Term::bounds_to_string` gives it, without its faults.
///
/// Where a line ends at the last column on the spacer of a wide character that wrapped into the
/// next line, it takes the first cell of the line before instead of that character, and from
/// the top line of a screen without history a line outside the grid. Here the text ends a cell
/// before, and the character comes from the line after.
///
/// Where a line starts with the second half of a wide character whose first half went, as
/// deleting characters leaves it, it reads the column before the first one. `repair_view` takes
/// such halves out of the lines on the screen, but not of those that went into the history
/// before it could. Here such a line starts a part of the text of its own, after that cell.
pub fn text_between<T>(term: &Term<T>, start: Point, end: Point) -> String {
    text_with(term, start, end, true)
}

/// The text of [`text_between`]; with `wrapped_wide`, a wide character that wrapped from the
/// end of the range into the next line belongs to it.
fn text_with<T>(term: &Term<T>, start: Point, end: Point, wrapped_wide: bool) -> String {
    let last = term.last_column();
    let mut text = String::new();
    let mut from = start;
    for line in start.line.0 + 1..=end.line.0 {
        let row = &term.grid()[Line(line)];
        if !row[Column(0)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        text += &part_between(term, from, Point::new(Line(line - 1), last), true);
        let before = &term.grid()[Line(line - 1)];
        let length = before.line_length();
        if length == Column(0) || !before[length - 1].flags.contains(Flags::WRAPLINE) {
            text.push('\n');
        }
        from = Point::new(Line(line), Column(0));
    }
    let row = &term.grid()[from.line];
    if from.column == Column(0) && row[Column(0)].flags.contains(Flags::WIDE_CHAR_SPACER) {
        // The cell shows as blank, as `repair_view` makes it.
        if end.line > from.line || end.column > Column(0) {
            if row.line_length() > Column(1) {
                text.push(' ');
            }
            from.column = Column(1);
        } else {
            return text;
        }
    }
    text + &part_between(term, from, end, wrapped_wide)
}

/// The text from `start` to `end` for [`text_between`], where no line after the first starts
/// with half a wide character.
fn part_between<T>(term: &Term<T>, start: Point, end: Point, wrapped_wide: bool) -> String {
    let last = term.last_column();
    let wrapped = end.column == last && end > start && term.grid()[end].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
    if !wrapped {
        return term.bounds_to_string(start, end);
    }
    let mut text = term.bounds_to_string(start, Point::new(end.line, last - 1));
    if wrapped_wide && end.line < term.bottommost_line() {
        let cell = &term.grid()[Line(end.line.0 + 1)][Column(0)];
        if cell.flags.contains(Flags::WIDE_CHAR) {
            text.push(cell.c);
            text.extend(cell.zerowidth().into_iter().flatten());
        }
    }
    text
}

/// The end for a search of `alacritty_terminal` that stops at `end`.
///
/// That search looks for the end of its range before it steps over the second half of a wide
/// character, and from the spacer at the end of a line that a wide character wrapped from over
/// the first cell of the next line too. An end that it steps over it never reaches: it goes on
/// around the grid forever. The end moves on to the cell the search stops at, which takes no
/// further text into the range.
fn search_end<T>(term: &Term<T>, mut end: Point) -> Point {
    let grid = term.grid();
    let last = term.last_column();
    if grid[end].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) && end.line < term.bottommost_line() {
        end = Point::new(end.line + 1, Column(0));
    }
    if (end.column == Column(0) && after_wrap(term, end.line))
        || (grid[end].flags.contains(Flags::WIDE_CHAR) && end.column < last)
    {
        end.column += 1;
    }
    end
}

/// Whether a wide character wrapped from the line before `line` into it.
fn after_wrap<T>(term: &Term<T>, line: Line) -> bool {
    line > term.topmost_line()
        && term.grid()[Line(line.0 - 1)][term.last_column()]
            .flags
            .contains(Flags::LEADING_WIDE_CHAR_SPACER)
}

/// Puts the view of `term` back where it can be, where `alacritty_terminal` can leave it
/// outside: scrolled back further than the history goes, which output into a region that
/// does not start at the top does while the view is scrolled back, and the cursor of the
/// selection mode in history that is gone, after a switch to the alternate screen or a
/// smaller history. A frame or a look at a cell there would read past the grid and end
/// Kudari with all its terminals. The view moves; a selection made with a cursor out of
/// place goes.
///
/// It also takes out the spacer of a wide character that DCH leaves in column 0 without the
/// character before it: the emulator steps one cell back from such a spacer, which from
/// column 0 hides the cursor, loses text from a copy, and ends Kudari with a move of the
/// cursor of the selection mode. The spacer becomes an empty cell, which it shows anyway.
/// Whether anything was out of place.
pub fn repair_view<T>(term: &mut Term<T>) -> bool {
    let mut repaired = repair_spacers(term);
    if term.grid().display_offset() > term.grid().history_size() {
        // Scrolling by nothing keeps the view within the history.
        term.grid_mut().scroll_display(Scroll::Delta(0));
        repaired = true;
    }
    let cursor = term.vi_mode_cursor.point;
    let within = cursor.grid_clamp(term, Boundary::Grid);
    if within != cursor {
        term.vi_mode_cursor.point = within;
        term.selection = None;
        repaired = true;
    }
    repaired
}

/// Takes out spacers of wide characters in column 0 in the lines of the screen, those that
/// show, the line of the cursor of the selection mode and the ends of the selection; see
/// [`repair_view`]. A spacer deeper in the history stays until one of these reaches it.
fn repair_spacers<T>(term: &mut Term<T>) -> bool {
    let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
    let mut repaired = false;
    let mut repair = |term: &mut Term<T>, line: i32| {
        if !(top..=bottom).contains(&line) {
            return;
        }
        let cell = &mut term.grid_mut()[Line(line)][Column(0)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            cell.flags.remove(Flags::WIDE_CHAR_SPACER);
            cell.c = ' ';
            repaired = true;
        }
    };
    // The lines that output writes to, and those that show while the view is scrolled back.
    let (lines, offset) = (term.screen_lines() as i32, term.grid().display_offset() as i32);
    for line in 0..lines {
        repair(term, line);
    }
    for line in -offset..(lines - offset).min(0) {
        repair(term, line);
    }
    repair(term, term.vi_mode_cursor.point.line.0);
    if let Some(range) = term.selection.as_ref().and_then(|selection| selection.to_range(term)) {
        repair(term, range.start.line.0);
        repair(term, range.end.line.0);
    }
    repaired
}

/// Whether typing changes the screen before any echo: a selection goes away, and a view
/// scrolled back jumps to the end of the history. Only then does a key need a frame of its own.
#[must_use]
pub fn typing_changes_view<T>(term: &Term<T>) -> bool {
    term.selection.is_some() || term.grid().display_offset() > 0
}

/// How far the wheel turned, in [`WHEEL_NOTCH`] units: from the pixels a touchpad moved,
/// one line to a cell, or else from the angle of the wheel.
#[must_use]
pub fn wheel_turn(angle: i32, pixels: i32, cell_height: f64) -> f64 {
    if pixels != 0 && cell_height > 0.0 {
        f64::from(pixels) / cell_height * WHEEL_NOTCH / NOTCH_LINES
    } else {
        f64::from(angle)
    }
}

/// The pixels of `wheel_turn` for an event that tells both, as Qt 6.12 does on Wayland. A
/// touchpad moves by pixels, with `gesture` while the fingers are on it. A wheel comes with the
/// pixels of its angle as well, 15 for a notch of 120, but turns by that angle: they would be
/// hardly a line. What else scrolls by pixels without a gesture, such as a pointing stick, has an
/// angle that Qt makes of them, 12 for each.
#[must_use]
pub fn touch_pixels(angle: i32, pixels: i32, gesture: bool) -> i32 {
    let wheel = !gesture && angle != 0 && angle.abs() < 10 * pixels.abs();
    if wheel { 0 } else { pixels }
}

/// Adds `turn` to `rest` and takes the whole steps of `step` out of it, up as positive. A
/// turn the other way starts again from nothing.
fn whole_steps(rest: &mut f64, turn: f64, step: f64) -> i32 {
    if *rest * turn < 0.0 {
        *rest = 0.0;
    }
    *rest += turn;
    let steps = (*rest / step).trunc();
    *rest -= steps * step;
    steps as i32
}

/// Whether the selection mode is on: it uses alacritty's vi mode.
pub fn selection_mode<T>(term: &Term<T>) -> bool {
    term.mode().contains(TermMode::VI)
}

/// Starts or ends the selection mode. Ending it drops the selection.
pub fn toggle_selection_mode<T: EventListener>(term: &mut Term<T>) -> Vec<Effect> {
    term.toggle_vi_mode();
    let active = selection_mode(term);
    if !active {
        term.selection = None;
    }
    vec![Effect::SelectionMode(active), Effect::Repaint]
}

/// True when the program in the terminal wants the mouse. Shift keeps it for selecting.
fn reports_mouse<T>(term: &Term<T>, modifiers: Modifiers, context: &Context) -> bool {
    !modifiers.contains(Modifiers::SHIFT) && context.tracks_mouse && term.mode().intersects(TermMode::MOUSE_MODE)
}

/// The report of a mouse event at a cell of the screen as it is shown.
fn mouse_report<T>(term: &Term<T>, event: MouseEvent, modifiers: Modifiers, point: Point) -> Option<Effect> {
    let line = point.line.0 + term.grid().display_offset() as i32;
    input::mouse_report(*term.mode(), event, modifiers, point.column.0, line.max(0) as usize).map(Effect::Write)
}

/// Whether a cell is on the grid as it is now. A point from before the program switched to
/// the alternate screen or cleared the scrollback can be outside it, and reading it there
/// would end Kudari with all terminals.
fn on_grid<T>(term: &Term<T>, point: Point) -> bool {
    let grid = term.grid();
    (grid.topmost_line()..=grid.bottommost_line()).contains(&point.line) && point.column.0 < term.columns()
}

/// The link at a cell: a hyperlink the program set, a web address, or with `files` the path
/// of an existing file. Only safe schemes count, and files that would start a program do not.
pub fn link_at<T>(term: &Term<T>, point: Point, files: bool, context: &Context) -> Option<Link> {
    match find_link(term, point, files, context.options)? {
        Found::Link(link) => Some(link),
        Found::Look(look) => look.resolve(context.directory, &context.options.link_schemes),
    }
}

/// The most characters of an address that a hint shows, but for its scheme and host, which it
/// always shows whole: longer ones lose the middle of the rest.
const MOST_SHOWN: usize = 120;

/// An address that a program set, as a hint can show it: what could hide or turn around
/// parts of it, control characters, the marks of the direction of text and characters without
/// width, shows as `�`. A long address loses the middle of its path, query or fragment, but
/// only in the plain form `scheme://host…`, where the host, with any user before an `@`, is
/// sure to show whole; any other form shows whole, as a parser of addresses can read the host
/// elsewhere in it than this one.
#[must_use]
pub fn shown_target(target: &str) -> String {
    let hidden = |character: char| {
        character.is_control()
            || crate::sessions::sets_direction(character)
            || matches!(character, '\u{00ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
    };
    let shown: Vec<char> = target
        .chars()
        .map(|character| if hidden(character) { '\u{fffd}' } else { character })
        .collect();
    if shown.len() <= MOST_SHOWN {
        return shown.into_iter().collect();
    }
    let Some(head) = plain_head(&shown) else {
        return shown.into_iter().collect();
    };
    let (head, rest) = shown.split_at(head);
    let room = MOST_SHOWN.saturating_sub(head.len());
    let mut text: String = head.iter().collect();
    if rest.len() <= room {
        text.extend(rest);
    } else {
        // The start and the end of the rest, around a `…`.
        let half = room.saturating_sub(1) / 2;
        text.extend(rest.iter().take(half));
        text.push('…');
        text.extend(rest.iter().skip(rest.len() - half));
    }
    text
}

/// How many characters of `address` are `scheme://user@host:port`, where the address has that
/// plain form, and what follows has nothing that a parser could take for a part of the host:
/// no `@`, and no `\`, which a parser of the web takes for a `/`.
fn plain_head(address: &[char]) -> Option<usize> {
    let colon = address.iter().position(|character| *character == ':')?;
    let scheme = address.get(..colon)?;
    let plain_scheme = scheme.first().is_some_and(char::is_ascii_alphabetic)
        && scheme
            .iter()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'));
    if !plain_scheme || address.get(colon + 1..colon + 3) != Some(&['/', '/'][..]) {
        return None;
    }
    let start = colon + 3;
    let length = address
        .get(start..)?
        .iter()
        .position(|character| matches!(character, '/' | '?' | '#' | '\\'))
        .unwrap_or(address.len() - start);
    let end = start + length;
    let rest = address.get(end..)?;
    (length > 0 && !rest.iter().any(|character| matches!(character, '@' | '\\'))).then_some(end)
}

/// What [`find_link`] finds at a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// A link that needs no look at the file system.
    Link(Link),
    /// One that may be a file.
    Look(Look),
}

impl Found {
    /// What opens it.
    #[must_use]
    pub fn opening(self) -> Effect {
        match self {
            Self::Link(link) => Effect::OpenLink(link.target),
            Self::Look(look) => Effect::OpenLook(look),
        }
    }
}

/// What a link that may be a file needs from the terminal, taken under its lock:
/// [`Look::resolve`] looks at the file system for it afterwards. A look at a slow or hanging
/// drive can take seconds, and the terminal must not stay locked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// A hyperlink of the program to a path on this computer, and its cells.
    local: Option<(String, Link)>,
    /// A web address in the words around the cell, which counts where the hyperlink does not.
    url: Option<Link>,
    /// The words around the cell, to look for a file in where neither counts.
    words: Option<Words>,
}

/// The words around a cell, on the lines that wrap into one another.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Words {
    text: String,
    /// The cell of the wrapped line where the words start.
    start: usize,
    /// The cell of the wrapped line where the line of the cell starts.
    row: usize,
    line: Line,
    columns: usize,
}

impl Words {
    /// The link of `cells` cells from cell `begin` of the wrapped line, as much of it as is on
    /// the line of the cell: the front end underlines that part.
    fn link(&self, target: String, begin: usize, cells: usize) -> Option<Link> {
        let from = begin.max(self.row);
        let to = (begin + cells).min(self.row + self.columns);
        (from < to).then(|| Link {
            target,
            start: Point::new(self.line, Column(from - self.row)),
            cells: to - from,
            hint: None,
        })
    }
}

impl Look {
    /// The link, looked up on the file system: the real path of a hyperlink to a file that
    /// may open, a web address, or a file in `directory` that the words name. Nothing under a
    /// mount on demand counts, which a look would mount.
    #[must_use]
    pub fn resolve(self, directory: &dyn Fn() -> Option<PathBuf>, schemes: &[String]) -> Option<Link> {
        let local = self.local.and_then(|(path, link)| {
            let real = crate::mounts::resolved(Path::new(&path))?;
            let target = crate::links::openable(&real.to_string_lossy(), schemes)?;
            Some(Link { target, ..link })
        });
        if local.is_some() {
            return local;
        }
        if self.url.is_some() {
            return self.url;
        }
        let words = self.words?;
        let (path, offset, cells) = file_in(&words.text, &directory()?)?;
        words.link(path, words.start + offset, cells)
    }
}

/// [`link_at`] up to the look at the file system: all it takes from the terminal.
pub fn find_link<T>(term: &Term<T>, point: Point, files: bool, options: &Options) -> Option<Found> {
    if !on_grid(term, point) {
        return None;
    }
    let grid = term.grid();
    let columns = term.columns();
    let cell = &grid[point.line][point.column];
    let hyperlink = cell.hyperlink().filter(|_| options.escaped_links);
    let mut local = None;
    if let Some(link) = hyperlink {
        let same = |column: usize| grid[point.line][Column(column)].hyperlink().as_ref() == Some(&link);
        let start = (0..point.column.0)
            .rev()
            .take_while(|column| same(*column))
            .last()
            .unwrap_or(point.column.0);
        let end = (point.column.0..columns)
            .take_while(|column| same(*column))
            .last()
            .unwrap_or(point.column.0);
        let found = |target: String| Link {
            target,
            start: Point::new(point.line, Column(start)),
            cells: end - start + 1,
            hint: None,
        };
        if is_safe_link(link.uri(), &options.link_schemes) {
            // A text such as `https://bank.example` can lead elsewhere: the address shows
            // before a click, where it differs.
            let text = text_between(
                term,
                Point::new(point.line, Column(start)),
                Point::new(point.line, Column(end)),
            );
            let hint = (text.trim() != link.uri()).then(|| shown_target(link.uri()));
            return Some(Found::Link(Link {
                hint,
                ..found(link.uri().to_string())
            }));
        }
        // A file of this computer, as `ls --hyperlink` names it with the name of the host:
        // it opens after the checks of a file in the text. Else the visible text counts.
        local = crate::marks::local_directory(link.uri())
            .filter(|_| files)
            .map(|path| (path.to_string_lossy().into_owned(), found(String::new())));
    }
    // An address can wrap onto the next lines, as the long ones for logging in often do.
    let (first, line) = wrapped_text(term, point.line);
    let row = (point.line.0 - first.0) as usize * columns;
    let words = word_span(&line, row + point.column.0).map(|(start, _, text)| Words {
        text,
        start,
        row,
        line: point.line,
        columns,
    });
    let url = words.as_ref().and_then(|words| {
        let url = url_in(&words.text)?;
        let offset = words
            .text
            .find(url.as_str())
            .map_or(0, |offset| words.text[..offset].chars().count());
        let cells = url.chars().count();
        words.link(url, words.start + offset, cells)
    });
    if local.is_none() && (url.is_some() || !files) {
        return url.map(Found::Link);
    }
    let words = words.filter(|_| files && url.is_none());
    (local.is_some() || words.is_some()).then_some(Found::Look(Look { local, url, words }))
}

/// The most cells that the lines of one wrapped line can have for links, so that a long
/// block of wrapped output costs little.
const WRAPPED_CELLS: usize = 8192;

/// The lines around `line` that wrap into one another, as the first of them and their
/// text, one character for each cell.
fn wrapped_text<T>(term: &Term<T>, line: Line) -> (Line, String) {
    let grid = term.grid();
    let columns = term.columns();
    let reach = i32::try_from(WRAPPED_CELLS / columns.max(1)).unwrap_or(1).max(1);
    let wraps = |line: Line| grid[line][Column(columns - 1)].flags.contains(Flags::WRAPLINE);
    let mut first = line;
    while first > grid.topmost_line() && line.0 - first.0 < reach && wraps(Line(first.0 - 1)) {
        first = Line(first.0 - 1);
    }
    let mut last = line;
    while last < grid.bottommost_line() && last.0 - line.0 < reach && wraps(last) {
        last = Line(last.0 + 1);
    }
    let text = (first.0..=last.0)
        .flat_map(|row| (0..columns).map(move |column| grid[Line(row)][Column(column)].c))
        .collect();
    (first, text)
}

/// Whether the selection covers a cell.
pub fn selection_contains<T>(term: &Term<T>, point: Point) -> bool {
    term.selection
        .as_ref()
        .and_then(|selection| selection.to_range(term))
        .is_some_and(|range| range.contains(point))
}

/// Selects the line of the cursor.
pub fn select_line<T>(term: &mut Term<T>) {
    let point = term.grid().cursor.point;
    term.selection = Some(Selection::new(SelectionType::Lines, point, Side::Left));
}

/// Selects the scrollback and the screen.
pub fn select_all<T>(term: &mut Term<T>) {
    let top = term.grid().topmost_line();
    let bottom = term.grid().bottommost_line();
    let last = term.grid().last_column();
    let mut selection = Selection::new(SelectionType::Simple, Point::new(top, Column(0)), Side::Left);
    selection.update(Point::new(bottom, last), Side::Right);
    term.selection = Some(selection);
}

/// The color named by the word at a cell, such as `#3daee9` or `tomato`.
pub fn color_word_at<T>(term: &Term<T>, point: Point) -> Option<String> {
    if !on_grid(term, point) {
        return None;
    }
    let line = &term.grid()[point.line];
    let text: String = (0..term.columns()).map(|column| line[Column(column)].c).collect();
    color_word(&text, point.column.0).map(str::to_string)
}

/// Scrolls by lines, up for positive ones. Returns how far the view moved.
pub fn scroll<T: EventListener>(term: &mut Term<T>, lines: i32) -> i32 {
    let before = term.grid().display_offset() as i32;
    term.scroll_display(Scroll::Delta(lines));
    term.grid().display_offset() as i32 - before
}

impl View {
    /// The links that the link numbers show and that the digits open.
    #[must_use]
    pub fn hints(&self) -> &[(String, i32, i32)] {
        &self.hints
    }

    pub fn set_hints(&mut self, hints: Vec<(String, i32, i32)>) {
        self.hints = hints;
    }

    /// Whether a search highlights all its matches, which new output can add to.
    #[must_use]
    pub fn highlighting(&self) -> bool {
        self.search.is_some()
    }

    /// The matches of the search on the screen, for "Highlight All Matches".
    #[must_use]
    pub fn matches(&self) -> &[Match] {
        &self.visible_matches
    }

    /// Whether moving the mouse selects text now.
    #[must_use]
    pub fn selecting(&self) -> bool {
        self.selecting
    }

    /// A key press that reaches the terminal: link numbers, scrolling, the selection mode,
    /// key binding files, and else what the program receives for the key.
    pub fn key<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        key: Key,
        modifiers: Modifiers,
        text: &str,
        context: &Context,
    ) -> Vec<Effect> {
        self.key_at(term, key, Physical::default(), modifiers, text, context)
    }

    /// [`Self::key`] with what the front end knows of the key on the keyboard; see
    /// [`Physical`].
    pub fn key_at<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        key: Key,
        physical: Physical,
        modifiers: Modifiers,
        text: &str,
        context: &Context,
    ) -> Vec<Effect> {
        let Physical { digit, base } = physical;
        // A character of AltGr on Windows, where Ctrl and Alt stand for it: typed as it is,
        // and Ctrl and Alt neither show the link numbers nor pick one.
        let (key, base, modifiers) = match input::altgr_text(modifiers, base, text) {
            Some(character) => (
                Key::Character(character),
                None,
                modifiers.without(Modifiers::CONTROL | Modifiers::ALT),
            ),
            None => (key, base, modifiers),
        };
        let options = context.options;
        let hints_held = !options.url_hints_modifiers.is_empty() && modifiers.held() == options.url_hints_modifiers;
        let mut effects = vec![Effect::Hints(hints_held)];
        let digit = digit.filter(|digit| (1..=9).contains(digit)).or(match key {
            Key::Character(character @ '1'..='9') => Some(character as u8 - b'0'),
            _ => None,
        });
        if let (true, Some(digit)) = (hints_held, digit) {
            // The numbers that are shown, not a new look at the files under the lock.
            let index = usize::from(digit - 1);
            if let Some(link) = pick_hint(&self.hints, index, options.reverse_url_hints) {
                effects.push(Effect::OpenLink(link.0.clone()));
                effects.push(Effect::Hints(false));
                return effects;
            }
        }

        // The alternate screen has no history: there, as in Konsole, programs such as `nano` get
        // the keys to select by pages.
        if modifiers.contains(Modifiers::SHIFT)
            && matches!(key, Key::PageUp | Key::PageDown)
            && !term.mode().contains(TermMode::ALT_SCREEN)
        {
            let page = scroll_page(term.screen_lines(), options);
            effects.push(Effect::Scroll(if key == Key::PageUp { page } else { -page }));
            return effects;
        }

        if selection_mode(term) {
            match selection_step(term, key, modifiers, text, options) {
                SelectionStep::Moved => effects.push(Effect::Refresh),
                SelectionStep::Leave(copied) => {
                    effects.extend(copied.map(Effect::Copy));
                    effects.extend(toggle_selection_mode(term));
                }
            }
            return effects;
        }

        let mode = *term.mode();
        let modes = keytab::Modes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            app_screen: mode.contains(TermMode::ALT_SCREEN),
            new_line: mode.contains(TermMode::LINE_FEED_NEW_LINE),
            app_keypad: mode.contains(TermMode::APP_KEYPAD),
        };
        let half = term.screen_lines() as i32 / 2;
        match keytab::find(&options.key_rules, key, modifiers, modes) {
            Some(keytab::Action::Text(bytes)) => {
                // Typing jumps to the end of the history; that shows at once, not with the echo.
                let jumps = term.grid().display_offset() > 0;
                effects.push(Effect::Type(bytes));
                if jumps {
                    effects.push(Effect::Refresh);
                }
            }
            Some(keytab::Action::Command(command)) => effects.push(match command {
                keytab::Command::Erase => Effect::Type(vec![0x7f]),
                keytab::Command::PageUp => Effect::Scroll(half),
                keytab::Command::PageDown => Effect::Scroll(-half),
                keytab::Command::LineUp => Effect::Scroll(1),
                keytab::Command::LineDown => Effect::Scroll(-1),
                keytab::Command::Top => Effect::Scroll(i32::MAX / 2),
                keytab::Command::Bottom => Effect::Scroll(i32::MIN / 2),
            }),
            None => {
                if let Some(bytes) = input::key_bytes_with_base(mode, key, base, modifiers, text) {
                    let changes = typing_changes_view(term);
                    term.selection = None;
                    effects.push(Effect::Type(bytes));
                    // Otherwise the frame comes with the echo: a frame before it would show
                    // the screen as it was and hold the echo back until the next one.
                    if changes {
                        effects.push(Effect::Refresh);
                    }
                }
            }
        }
        effects
    }

    /// A mouse button went down on a cell. `middle_paste` says what the middle button
    /// pastes: the primary selection, the clipboard, or nothing.
    #[allow(clippy::too_many_arguments, reason = "the parts of one mouse event")]
    pub fn press<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        (point, side): (Point, Side),
        button: Option<MouseButton>,
        clicks: i32,
        modifiers: Modifiers,
        middle_paste: Option<bool>,
        context: &Context,
    ) -> Vec<Effect> {
        let block = modifiers.contains(Modifiers::CONTROL | Modifiers::ALT);
        let opens_link = button == Some(MouseButton::Left) && modifiers.contains(Modifiers::CONTROL) && !block;
        if let Some(pressed) = button.filter(|_| reports_mouse(term, modifiers, context) && !opens_link) {
            self.pressed_button = Some(pressed);
            // A selection whose release got lost, when the window hid during a drag, ends.
            self.selecting = false;
            return mouse_report(term, MouseEvent::Press(pressed), modifiers, point)
                .into_iter()
                .collect();
        }
        match button {
            Some(MouseButton::Left) if opens_link => find_link(term, point, true, context.options)
                .map(Found::opening)
                .into_iter()
                .collect(),
            Some(MouseButton::Left) => {
                let kind = match clicks {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ if block => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                let extend = modifiers.contains(Modifiers::SHIFT) && term.selection.is_some();
                if extend {
                    if let Some(selection) = term.selection.as_mut() {
                        selection.update(point, side);
                    }
                } else {
                    term.selection = Some(Selection::new(kind, point, side));
                }
                if clicks == 3 && !extend && context.options.triple_click_forward {
                    // From the click to the end of the line instead of the whole line.
                    let end = Point::new(point.line, Column(term.columns() - 1));
                    let mut selection = Selection::new(SelectionType::Simple, point, Side::Left);
                    selection.update(end, Side::Right);
                    term.selection = Some(selection);
                }
                self.selecting = true;
                vec![Effect::Repaint]
            }
            Some(MouseButton::Middle) => middle_paste
                .map(|selection| Effect::Paste { selection })
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The mouse moved over a cell: it selects, or the program learns about it.
    pub fn motion<T>(
        &mut self,
        term: &mut Term<T>,
        (point, side): (Point, Side),
        modifiers: Modifiers,
        context: &Context,
    ) -> Vec<Effect> {
        if self.selecting {
            // Most moves stay in a cell, which changes nothing to draw. The selection itself
            // is compared, not the last point: output moves it under the pointer.
            let Some(selection) = term.selection.as_mut() else {
                return Vec::new();
            };
            let before = selection.clone();
            selection.update(point, side);
            return if *selection == before {
                Vec::new()
            } else {
                vec![Effect::Repaint]
            };
        }
        if !reports_mouse(term, modifiers, context) || self.last_motion == Some(point) {
            return Vec::new();
        }
        let report = mouse_report(term, MouseEvent::Motion(self.pressed_button), modifiers, point);
        if report.is_some() {
            self.last_motion = Some(point);
        }
        report.into_iter().collect()
    }

    /// A mouse button went up, over `point` if that is on the text. `clicked` says whether
    /// the mouse stayed where the button went down.
    #[allow(clippy::too_many_arguments, reason = "the parts of one mouse event")]
    pub fn release<T>(
        &mut self,
        term: &mut Term<T>,
        point: Option<Point>,
        button: Option<MouseButton>,
        modifiers: Modifiers,
        clicked: bool,
        auto_copy: bool,
        context: &Context,
    ) -> Vec<Effect> {
        // The press decides who gets the release, not the keys held now: Shift can go up or
        // down while the button is held, and the program must not see a release without a
        // press, nor miss the release of a press.
        if let Some(pressed) = self.pressed_button.take() {
            let tracking = context.tracks_mouse && term.mode().intersects(TermMode::MOUSE_MODE);
            let release = MouseEvent::Release(button.unwrap_or(pressed));
            return point
                .filter(|_| tracking)
                .and_then(|point| mouse_report(term, release, modifiers, point))
                .into_iter()
                .collect();
        }
        if !self.selecting {
            return Vec::new();
        }
        self.selecting = false;
        let opens =
            clicked && button == Some(MouseButton::Left) && modifiers.is_empty() && context.options.open_links_by_click;
        if let Some(found) = point
            .filter(|_| opens)
            .and_then(|point| find_link(term, point, true, context.options))
        {
            return vec![found.opening()];
        }
        // A finished selection goes into the primary selection, as in other terminals. Its text
        // is made only then: for a long history it takes a while, with the terminal locked.
        if !auto_copy {
            return Vec::new();
        }
        selected_text(term, context.options)
            .map(Effect::CopyPrimary)
            .into_iter()
            .collect()
    }

    /// The wheel turned by `turn` over `point`, up as positive; see [`wheel_turn`]. The
    /// program learns about each whole notch, full-screen programs get an arrow key for each
    /// line, or the view scrolls by the lines. A turn of nothing, as a sideways wheel or the
    /// start of a gesture on a touchpad sends, does nothing.
    pub fn wheel<T>(
        &mut self,
        term: &Term<T>,
        point: Option<Point>,
        turn: f64,
        alternate_scrolling: bool,
        context: &Context,
    ) -> Vec<Effect> {
        if turn == 0.0 {
            return Vec::new();
        }
        if reports_mouse(term, Modifiers::NONE, context) {
            let notches = whole_steps(&mut self.wheel_rest, turn, WHEEL_NOTCH);
            let event = if notches > 0 {
                MouseEvent::WheelUp
            } else {
                MouseEvent::WheelDown
            };
            let report = point
                .filter(|_| notches != 0)
                .and_then(|point| mouse_report(term, event, Modifiers::NONE, point));
            let Some(Effect::Write(report)) = report else {
                return Vec::new();
            };
            // What the program draws in answer comes as output, with its own frame.
            return vec![Effect::Write(report.repeat(notches.unsigned_abs() as usize))];
        }
        let lines = whole_steps(&mut self.wheel_rest, turn, WHEEL_NOTCH / NOTCH_LINES);
        if lines == 0 {
            Vec::new()
        } else if !Self::wheel_scrolls(term, alternate_scrolling, context) {
            let arrow = if lines > 0 { "\x1bOA" } else { "\x1bOB" };
            let count = (lines.unsigned_abs() as usize).min(term.screen_lines());
            vec![Effect::Write(arrow.repeat(count).into_bytes())]
        } else {
            vec![Effect::Scroll(lines)]
        }
    }

    /// Whether the wheel scrolls the history, and is not for the program in the terminal.
    pub fn wheel_scrolls<T>(term: &Term<T>, alternate_scrolling: bool, context: &Context) -> bool {
        let arrows = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        !(reports_mouse(term, Modifiers::NONE, context) || alternate_scrolling && term.mode().contains(arrows))
    }

    /// The steps to zoom by after the wheel turned by `turn` with Ctrl held: one for each
    /// notch, up as larger.
    pub fn wheel_zoom(&mut self, turn: f64) -> i32 {
        if turn == 0.0 {
            return 0;
        }
        whole_steps(&mut self.zoom_rest, turn, WHEEL_NOTCH)
    }

    /// Searches from the selection, or from the cursor, and selects what it finds. With
    /// `highlight_all`, the search stays for [`Self::matches`] and [`Self::search_lines`].
    /// Returns whether something was found.
    #[allow(clippy::fn_params_excessive_bools, reason = "the options of the search bar")]
    pub fn find<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        pattern: &str,
        backwards: bool,
        case_sensitive: bool,
        regular_expression: bool,
        highlight_all: bool,
    ) -> bool {
        let pattern = search_pattern(pattern, case_sensitive, regular_expression);
        // A pattern that matches nothing at all, as an empty one or `x*`, finds no text to
        // show, and the search of the emulator can go on forever over such matches.
        let matches_nothing = regex_automata::meta::Regex::new(&pattern).map_or(true, |regex| regex.is_match(""));
        let Some(mut regex) = RegexSearch::new(&pattern).ok().filter(|_| !matches_nothing) else {
            // The matches of the pattern before do not belong to this one.
            self.clear_search();
            return false;
        };
        let range = term.selection.as_ref().and_then(|selection| selection.to_range(term));
        // From the cell after the match, around the end of the grid as the search goes: a
        // match in the last cell would else be found again and again.
        let origin = match (range, backwards) {
            (Some(range), false) => range.end.add(term, Boundary::None, 1),
            (Some(range), true) => range.start.sub(term, Boundary::None, 1),
            (None, _) => term.grid().cursor.point,
        };
        let top = Point::new(term.topmost_line(), Column(0));
        let bottom = Point::new(term.bottommost_line(), term.last_column());
        let found = if backwards {
            // The last match up to the origin, else the last one of all, around the start.
            let before = matches_between(term, &mut regex, top, origin, MOST_MATCHES);
            before
                .into_iter()
                .rev()
                .find(|found| *found.start() <= origin)
                .or_else(|| matches_between(term, &mut regex, origin, bottom, MOST_MATCHES).pop())
        } else {
            // The first match from the origin on, else the first one of all, around the end.
            matches_between(term, &mut regex, origin, bottom, 1)
                .pop()
                .or_else(|| matches_between(term, &mut regex, top, origin, 1).pop())
        };
        if let Some(found) = &found {
            let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
            selection.update(*found.end(), Side::Right);
            term.selection = Some(selection);
            term.scroll_to_point(*found.start());
        }
        self.search = highlight_all.then_some(regex);
        found.is_some()
    }

    /// While a pattern is typed: the nearest match above the cursor, or above the match
    /// selected, within `lines` lines of it, as only that is quick in a long history; the
    /// newest match is the one a search while typing looks for. `Some(true)` when it found
    /// one, `Some(false)` when the pattern finds nothing at all, and `None` when it found none
    /// so near, for [`View::find`] to decide.
    pub fn find_near<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        pattern: &str,
        case_sensitive: bool,
        regular_expression: bool,
        highlight_all: bool,
        lines: usize,
    ) -> Option<bool> {
        let pattern = search_pattern(pattern, case_sensitive, regular_expression);
        let matches_nothing = regex_automata::meta::Regex::new(&pattern).map_or(true, |regex| regex.is_match(""));
        let Some(mut regex) = RegexSearch::new(&pattern).ok().filter(|_| !matches_nothing) else {
            self.clear_search();
            return Some(false);
        };
        let range = term.selection.as_ref().and_then(|selection| selection.to_range(term));
        let origin = range.map_or(term.grid().cursor.point, |range| {
            range.start.sub(term, Boundary::None, 1)
        });
        let reach = i32::try_from(lines).unwrap_or(i32::MAX);
        let top = Line(origin.line.0.saturating_sub(reach)).max(term.topmost_line());
        let found = matches_between(term, &mut regex, Point::new(top, Column(0)), origin, MOST_MATCHES)
            .into_iter()
            .rev()
            .find(|found| *found.start() <= origin);
        if let Some(found) = &found {
            let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
            selection.update(*found.end(), Side::Right);
            term.selection = Some(selection);
            term.scroll_to_point(*found.start());
        }
        self.search = highlight_all.then_some(regex);
        found.is_some().then_some(true)
    }

    /// Finds the matches on the screen again, after it changed.
    pub fn update_matches<T>(&mut self, term: &Term<T>) {
        self.visible_matches = match self.search.as_mut() {
            Some(regex) => {
                let top = -(term.grid().display_offset() as i32);
                let start = Point::new(Line(top), Column(0));
                let end = Point::new(Line(top + term.screen_lines() as i32 - 1), term.last_column());
                matches_between(term, regex, start, end, MOST_MATCHES)
            }
            None => Vec::new(),
        };
    }

    /// Where the matches lie in the scrollback, as fractions from its top, for a scrollbar
    /// of `rows` pixel rows: one match a row is all it can show, so after a match the search
    /// goes on from the first line of the next row. That reaches the end of a long history
    /// with a frequent pattern, at most `rows` searches, and a rare one is a single search
    /// through it all. `None` without a search to highlight.
    pub fn search_lines<T>(&mut self, term: &Term<T>, rows: usize) -> Option<Vec<f64>> {
        let regex = self.search.as_mut()?;
        let top = -(term.grid().history_size() as i32);
        let end = Point::new(Line(term.screen_lines() as i32 - 1), term.last_column());
        // Lines counted from the top of the history.
        let count = (end.line.0 - top + 1) as usize;
        let rows = rows.clamp(1, count);
        let mut lines = Vec::new();
        let mut start = Point::new(Line(top), Column(0));
        while start <= end {
            let Some(found) = matches_between(term, regex, start, end, 1).pop() else {
                break;
            };
            let at = (found.start().line.0 - top).max(0) as usize;
            lines.push(at as f64 / count as f64);
            // On from the first line of the next row, where row r holds the lines from
            // r * count / rows on, but after the match, which can reach into that row.
            let row = at * rows / count;
            let next = ((row + 1) * count).div_ceil(rows).max(at + 1);
            if next >= count || *found.end() >= end {
                break;
            }
            start = Point::new(Line(top + next as i32), Column(0)).max(found.end().add(term, Boundary::None, 1));
        }
        Some(lines)
    }

    /// Whether there is a search to highlight.
    #[must_use]
    pub fn searches(&self) -> bool {
        self.search.is_some()
    }

    /// Closes the search and drops what it selected.
    pub fn end_search<T>(&mut self, term: &mut Term<T>) {
        self.clear_search();
        term.selection = None;
    }

    /// Forgets the pattern and its matches, as for an empty search field; the selection stays.
    pub fn clear_search(&mut self) {
        self.search = None;
        self.visible_matches.clear();
    }
}

/// What a key did in the selection mode.
#[derive(Debug, PartialEq)]
enum SelectionStep {
    /// The cursor, the selection or the view changed.
    Moved,
    /// The mode ends, after copying the selected text if there is some.
    Leave(Option<String>),
}

/// Keys of the selection mode: vi motions move the cursor, `v` and `V` select, `y` or Return
/// copy and Escape leaves.
fn selection_step<T: EventListener>(
    term: &mut Term<T>,
    key: Key,
    modifiers: Modifiers,
    text: &str,
    options: &Options,
) -> SelectionStep {
    let motion = match (key, text) {
        (Key::Left, _) | (_, "h") => Some(ViMotion::Left),
        (Key::Right, _) | (_, "l") => Some(ViMotion::Right),
        (Key::Up, _) | (_, "k") => Some(ViMotion::Up),
        (Key::Down, _) | (_, "j") => Some(ViMotion::Down),
        (Key::Home, _) | (_, "0") => Some(ViMotion::First),
        (Key::End, _) | (_, "$") => Some(ViMotion::Last),
        (_, "w") => Some(ViMotion::WordRight),
        (_, "b") => Some(ViMotion::WordLeft),
        (_, "H") => Some(ViMotion::High),
        (_, "M") => Some(ViMotion::Middle),
        (_, "L") => Some(ViMotion::Low),
        _ => None,
    };
    if let Some(motion) = motion {
        term.vi_motion(motion);
        let point = term.vi_mode_cursor.point;
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    } else if matches!(key, Key::PageUp | Key::PageDown) {
        let page = scroll_page(term.screen_lines(), options);
        term.scroll_display(Scroll::Delta(if key == Key::PageUp { page } else { -page }));
    } else if text == "v" || (key == Key::Character('V') && modifiers.contains(Modifiers::CONTROL)) {
        // Qt gives Ctrl+V the text of the control character, so the key tells the block.
        let point = term.vi_mode_cursor.point;
        let kind = if modifiers.contains(Modifiers::CONTROL) {
            SelectionType::Block
        } else {
            SelectionType::Simple
        };
        term.selection = match term.selection {
            Some(_) => None,
            None => Some(Selection::new(kind, point, Side::Left)),
        };
    } else if text == "V" {
        let point = term.vi_mode_cursor.point;
        term.selection = Some(Selection::new(SelectionType::Lines, point, Side::Left));
    } else if text == "y" || matches!(key, Key::Return | Key::Enter) {
        return SelectionStep::Leave(selected_text(term, options));
    } else if key == Key::Escape {
        return SelectionStep::Leave(None);
    }
    SelectionStep::Moved
}

/// Only these schemes open from the terminal. Text printed by a program must not be
/// able to start arbitrary handlers such as custom URL schemes or local files.
#[must_use]
pub fn is_safe_link(uri: &str, schemes: &[String]) -> bool {
    schemes.iter().any(|scheme| uri.starts_with(scheme.as_str()))
}

/// The word that can name a color at a column: `#rgb` to `#rrrrggggbbbb`, or letters.
#[must_use]
pub fn color_word(line: &str, column: usize) -> Option<&str> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '#';
    let characters: Vec<(usize, char)> = line.char_indices().collect();
    if !is_word(characters.get(column)?.1) {
        return None;
    }
    let before = characters.get(..column)?;
    let first = before
        .iter()
        .rposition(|(_, c)| !is_word(*c))
        .map_or(0, |index| index + 1);
    let last = characters
        .iter()
        .skip(column)
        .position(|(_, c)| !is_word(*c))
        .map(|index| index + column);
    let start = characters.get(first)?.0;
    let end = last
        .and_then(|last| characters.get(last))
        .map_or(line.len(), |(offset, _)| *offset);
    let word = line.get(start..end)?;
    let valid = match word.strip_prefix('#') {
        Some(digits) => (3..=12).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
        None => (3..=20).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_alphabetic()),
    };
    valid.then_some(word)
}

/// A word on the screen that can be a link: a web address is one at once, a file only the
/// file system can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintWord {
    pub word: String,
    pub url: Option<String>,
    pub line: i32,
    pub column: i32,
}

/// The words on the screen, top to bottom, for the link numbers. Reads no file, so it can
/// run under the lock of the terminal.
#[must_use]
pub fn hint_words<T>(term: &Term<T>) -> Vec<HintWord> {
    let offset = term.grid().display_offset() as i32;
    let columns = term.columns().max(1);
    let screen_lines = term.screen_lines() as i32;
    let mut words = Vec::new();
    let mut screen_line = 0;
    while screen_line < screen_lines {
        // A word that wraps is one word, with one number where it starts.
        let (first, text) = wrapped_text(term, Line(screen_line - offset));
        let line_of = |index: usize| first.0 + (index / columns) as i32 + offset;
        for (start, end, word) in words_in(&text) {
            let (top, bottom) = (line_of(start), line_of(end - 1));
            if bottom < 0 || top >= screen_lines {
                continue;
            }
            // One that starts above the screen gets its number at the top.
            let (line, column) = if top < 0 {
                (0, 0)
            } else {
                (top, (start % columns) as i32)
            };
            words.push(HintWord {
                url: url_in(&word),
                word,
                line,
                column,
            });
        }
        screen_line = line_of(text.chars().count().max(1) - 1) + 1;
    }
    words
}

/// The links among `words`, top to bottom, as `(target, screen line, column)`. `file` looks
/// up the names that are no web address until `deadline`, each name once; those after it
/// are left out. On a slow or hanging network drive a look can take seconds, so this runs
/// on a thread of its own, without the lock of the terminal.
pub fn hint_links(
    words: &[HintWord],
    deadline: Option<Instant>,
    mut file: impl FnMut(&str) -> Option<String>,
) -> Vec<(String, i32, i32)> {
    let mut known: HashMap<&str, Option<String>> = HashMap::new();
    let mut links = Vec::new();
    for word in words {
        let target = match &word.url {
            Some(url) => Some(url.clone()),
            None => match known.get(word.word.as_str()) {
                Some(found) => found.clone(),
                None if deadline.is_none_or(|deadline| Instant::now() < deadline) => {
                    let found = file(&word.word);
                    known.insert(&word.word, found.clone());
                    found
                }
                None => None,
            },
        };
        if let Some(target) = target {
            links.push((target, word.line, word.column));
        }
    }
    links
}

/// Links on the screen, top to bottom, as `(target, screen line, column)`.
#[must_use]
pub fn links_on_screen<T>(term: &Term<T>, directory: Option<&Path>) -> Vec<(String, i32, i32)> {
    hint_links(&hint_words(term), None, |word| {
        directory.and_then(|directory| existing_file(word, directory))
    })
}

/// The words of `text` as `(start, end, word)`, counted in characters, in one pass.
fn words_in(text: &str) -> Vec<(usize, usize, String)> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut start = 0;
    let mut length = 0;
    for (index, character) in text.chars().enumerate() {
        length = index + 1;
        if ends_word(character) {
            if !word.is_empty() {
                words.push((start, index, std::mem::take(&mut word)));
            }
        } else {
            if word.is_empty() {
                start = index;
            }
            word.push(character);
        }
    }
    if !word.is_empty() {
        words.push((start, length, word));
    }
    words
}

/// The links that get a number: the first nine, or the last nine when reversed.
#[must_use]
pub fn visible_hints(links: &[(String, i32, i32)], reverse: bool) -> Vec<(usize, &(String, i32, i32))> {
    (0..links.len().min(9))
        .filter_map(|index| pick_hint(links, index, reverse).map(|link| (index, link)))
        .collect()
}

#[must_use]
pub fn pick_hint(links: &[(String, i32, i32)], index: usize, reverse: bool) -> Option<&(String, i32, i32)> {
    if reverse {
        links
            .len()
            .checked_sub(index + 1)
            .and_then(|position| links.get(position))
    } else {
        links.get(index)
    }
}

/// Whether a character ends a word that can be a link. Typographic quotes end it as the
/// plain ones do: `„https://kde.org“`.
fn ends_word(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '<' | '>' | '`' | '„' | '“' | '”' | '‚' | '‘' | '’' | '«' | '»' | '‹' | '›'
        )
}

/// The word around column `index` as `(start, end, text)`.
fn word_span(line: &str, index: usize) -> Option<(usize, usize, String)> {
    let characters: Vec<char> = line.chars().collect();
    let is_end = ends_word;
    if is_end(*characters.get(index)?) {
        return None;
    }
    let start = characters
        .get(..index)?
        .iter()
        .rposition(|c| is_end(*c))
        .map_or(0, |i| i + 1);
    let end = characters
        .iter()
        .skip(index)
        .position(|c| is_end(*c))
        .map_or(characters.len(), |i| i + index);
    Some((start, end, characters.get(start..end)?.iter().collect()))
}

/// `text` without what ends the sentence around it: any of `punctuation` at its end, and a
/// closing bracket that opens nowhere in it. `…/Rust_(language)` keeps its own bracket, and
/// `(…/x).` loses the one around it.
fn trim_sentence_end<'a>(mut text: &'a str, punctuation: &[char]) -> &'a str {
    while let Some(last) = text.chars().next_back() {
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let unmatched = open.is_some_and(|open| text.matches(last).count() > text.matches(open).count());
        if !unmatched && !punctuation.contains(&last) {
            break;
        }
        text = &text[..text.len() - last.len_utf8()];
    }
    text
}

/// Finds a web address inside a word, without trailing punctuation.
fn url_in(word: &str) -> Option<String> {
    let begin = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| word.find(scheme))
        .min()?;
    let url = trim_sentence_end(&word[begin..], &['.', ',', ';', ':', '!', '?']);
    url.split_once("://")
        .is_some_and(|(_, rest)| !rest.is_empty())
        .then(|| url.to_string())
}

/// Finds a web address in `line` that covers column `index`.
#[cfg(test)]
fn url_at(line: &str, index: usize) -> Option<String> {
    url_in(&word_span(line, index)?.2)
}

/// Resolves a word to an existing file. Text printed by a program must not start other
/// programs through a click, so executables and desktop entries do not count.
#[must_use]
pub fn existing_file(word: &str, directory: &Path) -> Option<String> {
    file_in(word, directory).map(|(target, _, _)| target)
}

/// The file that a word names, as `(target, first character, characters)`: the path with
/// the place in it, and the part of the word that names them. See [`existing_file`].
fn file_in(word: &str, directory: &Path) -> Option<(String, usize, usize)> {
    // GCC, `rustc` and `grep -n` end the place with a colon: `main.c:10:5:`.
    let punctuation = ['.', ',', ';', ':'];
    let whole = trim_sentence_end(word, &punctuation);
    if let Some(target) = file_named(whole, directory) {
        return Some((target, 0, whole.chars().count()));
    }
    // Node.js puts it in brackets: `at f (/app/index.js:10:5)`. A name can start with a
    // bracket of its own, so this comes second.
    let inner = word.trim_start_matches(['(', '[', '{']);
    let skipped = word.len() - inner.len();
    let inner = trim_sentence_end(inner, &punctuation);
    (skipped > 0)
        .then(|| file_named(inner, directory))
        .flatten()
        .map(|target| (target, skipped, inner.chars().count()))
}

/// The file of `name:line:column`, or of `name(line,column)` as `tsc` and MSVC write it.
fn file_named(word: &str, directory: &Path) -> Option<String> {
    let name = name_of(word, cfg!(not(unix)))?;
    if let Some(target) = file_at(name, &word[name.len()..], directory) {
        return Some(target);
    }
    let (stem, place) = name.strip_suffix(')')?.rsplit_once('(')?;
    let numbers: Vec<&str> = place.split(',').collect();
    let valid = word.len() == name.len()
        && numbers.len() <= 2
        && numbers
            .iter()
            .all(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));
    valid
        .then(|| file_at(stem, &format!(":{}", numbers.join(":")), directory))
        .flatten()
}

/// The name in `name:line:column`. With `drives`, a drive such as `C:\` or `C:/` is part of
/// it; `C:name`, which is relative to the current folder of the drive, is not.
fn name_of(word: &str, drives: bool) -> Option<&str> {
    let bytes = word.as_bytes();
    let drive = drives
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && matches!(bytes.get(2), Some(b'\\' | b'/'));
    let skip = if drive { 3 } else { 0 };
    let end = word[skip..].find(':').map_or(word.len(), |index| index + skip);
    Some(&word[..end]).filter(|name| !name.is_empty())
}

/// The file `name` in `directory`, with `position` after it if that is `:line[:column]`.
fn file_at(name: &str, position: &str, directory: &Path) -> Option<String> {
    // Even looking at a file on a share would make Windows log in to its server.
    if name.is_empty() || crate::links::is_remote(name) {
        return None;
    }
    let path = match name.strip_prefix("~/") {
        Some(rest) => crate::process::home()?.join(rest),
        None => directory.join(name),
    };
    let real = crate::mounts::resolved(&path)?;
    let metadata = std::fs::metadata(&real).ok()?;
    let plain = metadata.is_file() && is_inert(&real, &metadata);
    // A link named as a desktop entry, to a file that is not named so.
    let desktop_entry = names_desktop_entry(&path);
    let is_position = position
        .split(':')
        .skip(1)
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    let position = if is_position { position } else { "" };
    (plain && !desktop_entry).then(|| format!("{}{position}", path.to_string_lossy()))
}

/// Whether opening a file starts nothing but a viewer or an editor: on Unix, any file that
/// is not executable and no desktop entry, which can start a program or open an address.
#[cfg(unix)]
#[must_use]
pub fn is_inert(path: &Path, metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 == 0 && !is_desktop_entry(path, metadata)
}

/// Whether `path` has the name of a desktop entry, in any case: `.desktop` or `.kdelnk`.
fn names_desktop_entry(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("desktop") || extension.eq_ignore_ascii_case("kdelnk"))
}

/// Whether the file at `path` is a desktop entry by its name or by how it begins, as the MIME
/// database of freedesktop.org tells `application/x-desktop`, which `KIO` opens by what it
/// says: `[Desktop Entry]` within its first 32 bytes, or one of the other starts of it. Only
/// a regular file is read, without waiting for one that is not, and at most 64 bytes of it.
#[cfg(unix)]
fn is_desktop_entry(path: &Path, metadata: &std::fs::Metadata) -> bool {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    if names_desktop_entry(path) {
        return true;
    }
    if !metadata.is_file() {
        return false;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    // The name can lead elsewhere by now.
    if !file.metadata().is_ok_and(|opened| opened.is_file()) {
        return false;
    }
    let mut start = Vec::with_capacity(64);
    let _ = file.take(64).read_to_end(&mut start);
    starts_as_desktop_entry(&start)
}

/// Whether `start` is how a desktop entry begins; see [`is_desktop_entry`].
#[cfg(unix)]
fn starts_as_desktop_entry(start: &[u8]) -> bool {
    const AT_START: [&[u8]; 4] = [
        b"[Desktop Action",
        b"[KDE Desktop Entry]",
        b"# Config File",
        b"# KDE Config File",
    ];
    const ENTRY: &[u8] = b"[Desktop Entry]";
    AT_START.iter().any(|prefix| start.starts_with(prefix))
        || (0..=32).any(|offset| start.get(offset..).is_some_and(|rest| rest.starts_with(ENTRY)))
}

/// Whether opening a file starts nothing but a viewer or an editor. On Windows the
/// extension decides what opens it, and too many run code to list them all, from `.exe` to
/// `.py` once Python is installed, so only types known to be inert count.
#[cfg(not(unix))]
#[must_use]
pub fn is_inert(path: &Path, _: &std::fs::Metadata) -> bool {
    const INERT: [&str; 62] = [
        "txt", "text", "md", "markdown", "rst", "adoc", "log", "csv", "tsv", "json", "jsonc", "toml", "yaml", "yml",
        "ini", "cfg", "conf", "diff", "patch", "tex", "rs", "c", "h", "cc", "cpp", "cxx", "hpp", "hxx", "cs", "go",
        "java", "kt", "swift", "css", "scss", "sql", "xml", "pdf", "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico",
        "tif", "tiff", "mp3", "wav", "flac", "ogg", "mp4", "mkv", "webm", "mov", "docx", "xlsx", "pptx", "odt", "ods",
        "odp", "rtf",
    ];
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| INERT.iter().any(|inert| extension.eq_ignore_ascii_case(inert)))
}

/// Lines moved by Shift+Page Up and Page Down.
#[must_use]
pub fn scroll_page(lines: usize, options: &Options) -> i32 {
    if options.scroll_full_page {
        lines as i32
    } else {
        (lines as i32 / 2).max(1)
    }
}

/// The selection as text, trimmed as configured.
#[must_use]
pub fn selected_text<T>(term: &Term<T>, options: &Options) -> Option<String> {
    let selection = term.selection.as_ref()?;
    let range = selection.to_range(term)?;
    let text = match selection.ty {
        SelectionType::Block => block_text(term, range.start, range.end),
        SelectionType::Lines => text_between(term, range.start, range.end) + "\n",
        _ => text_between(term, range.start, range.end),
    };
    if !options.trim_leading && !options.trim_trailing {
        return Some(text);
    }
    Some(trim_lines(&text, options.trim_leading, options.trim_trailing))
}

/// The text of a block from `start` to `end`, as `Term::selection_to_string` gives it, without
/// the faults that [`text_between`] goes around: each line of the block can end on the spacer
/// of a wide character that wrapped, and start with half of one.
fn block_text<T>(term: &Term<T>, start: Point, end: Point) -> String {
    (start.line.0..=end.line.0)
        .map(|line| {
            // As the emulator does: the wide character that wrapped belongs to the last line,
            // and to the others only where the block does not start at the first column.
            let wrapped_wide = line == end.line.0 || start.column.0 != 0;
            let (from, to) = (Point::new(Line(line), start.column), Point::new(Line(line), end.column));
            text_with(term, from, to, wrapped_wide).trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn trim_lines(text: &str, leading: bool, trailing: bool) -> String {
    let trimmed: Vec<&str> = text
        .split('\n')
        .map(|line| {
            let line = if leading { line.trim_start() } else { line };
            if trailing { line.trim_end() } else { line }
        })
        .collect();
    trimmed.join("\n")
}

fn html_escape(character: char, html: &mut String) {
    match character {
        '<' => html.push_str("&lt;"),
        '>' => html.push_str("&gt;"),
        '&' => html.push_str("&amp;"),
        _ => html.push(character),
    }
}

/// The most cells of a selection that a copy gives as HTML as well: each can take a span of
/// its own, about 110 bytes, and a selection beyond this copies as plain text alone.
pub const MOST_HTML_CELLS: usize = 2_000_000;

/// How a cell looks in the HTML of a copy, to compare with the cell before it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CellStyle {
    foreground: Rgb,
    background: Option<Rgb>,
    bold: bool,
    italic: bool,
    underline: bool,
}

impl CellStyle {
    /// The span that starts the style.
    fn open(self, html: &mut String) {
        use std::fmt::Write as _;
        let Rgb { r, g, b } = self.foreground;
        let _ = write!(html, "<span style=\"color:#{r:02x}{g:02x}{b:02x}");
        if let Some(Rgb { r, g, b }) = self.background {
            let _ = write!(html, ";background-color:#{r:02x}{g:02x}{b:02x}");
        }
        if self.bold {
            html.push_str(";font-weight:bold");
        }
        if self.italic {
            html.push_str(";font-style:italic");
        }
        if self.underline {
            html.push_str(";text-decoration:underline");
        }
        html.push_str("\">");
    }
}

/// The selection with its colors and styles, for pasting into rich text editors; nothing for
/// one of more than [`MOST_HTML_CELLS`] cells.
#[must_use]
pub fn selection_html<T>(term: &Term<T>, bold_intense: bool) -> String {
    let Some(range) = term.selection.as_ref().and_then(|selection| selection.to_range(term)) else {
        return String::new();
    };
    let scheme = colors::active();
    let palette = term.colors();
    let grid = term.grid();
    let columns = term.columns();
    let lines = (range.end.line.0 - range.start.line.0 + 1) as usize;
    if lines.saturating_mul(columns) > MOST_HTML_CELLS {
        return String::new();
    }
    let hex = |color: Rgb| format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b);
    let mut html = format!(
        "<pre style=\"color:{};background-color:{};font-family:monospace\">",
        hex(scheme.foreground),
        hex(scheme.background)
    );
    for line in range.start.line.0..=range.end.line.0 {
        let first = if range.is_block || line == range.start.line.0 {
            range.start.column.0
        } else {
            0
        };
        let last = if range.is_block || line == range.end.line.0 {
            range.end.column.0
        } else {
            columns - 1
        };
        let row = &grid[Line(line)];
        // A line that wraps into the next goes on there, as in the copied text: no break, and
        // its spaces at the end stay.
        let wrapped =
            !range.is_block && last == columns - 1 && row[Column(columns - 1)].flags.contains(Flags::WRAPLINE);
        let end = if wrapped {
            last + 1
        } else {
            (first..=last)
                .rev()
                .find(|column| row[Column(*column)].c != ' ')
                .map_or(first, |column| column + 1)
        };
        let mut style: Option<CellStyle> = None;
        for column in first..end.min(columns) {
            let cell = &row[Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            // The colors as the terminal shows them: bold, faint, inverse and hidden.
            let (mut foreground, back) = crate::render::cell_colors(cell, palette, &scheme, bold_intense);
            if cell.flags.contains(Flags::HIDDEN) {
                foreground = back;
            }
            let wanted = CellStyle {
                foreground,
                background: (back != scheme.background).then_some(back),
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
            };
            if style != Some(wanted) {
                if style.is_some() {
                    html.push_str("</span>");
                }
                wanted.open(&mut html);
                style = Some(wanted);
            }
            html_escape(cell.c, &mut html);
            for character in cell.zerowidth().into_iter().flatten() {
                html_escape(*character, &mut html);
            }
        }
        if style.is_some() {
            html.push_str("</span>");
        }
        if line != range.end.line.0 && !wrapped {
            html.push('\n');
        }
    }
    html.truncate(html.trim_end().len());
    html.push_str("</pre>");
    html
}

/// Builds the pattern for the search bar; alacritty's own default is smart case.
#[must_use]
pub fn search_pattern(text: &str, case_sensitive: bool, regular_expression: bool) -> String {
    let body = if regular_expression {
        text.to_string()
    } else {
        text.chars()
            .flat_map(|c| {
                let special = "\\.+*?()|[]{}^$#&-~".contains(c);
                special.then_some('\\').into_iter().chain([c])
            })
            .collect()
    };
    format!("{}{body}", if case_sensitive { "(?-i)" } else { "(?i)" })
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use alacritty_terminal::event::VoidListener;

    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    static OPTIONS: LazyLock<Options> = LazyLock::new(Options::default);

    /// A terminal of 20 columns and 5 lines that has received `output`.
    fn term_with(output: &str) -> Term<VoidListener> {
        term_of(20, output)
    }

    /// A terminal of `columns` columns and 5 lines that has received `output`.
    fn term_of(columns: usize, output: &str) -> Term<VoidListener> {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
        let size = alacritty_terminal::term::test::TermSize::new(columns, 5);
        let mut term = Term::new(
            alacritty_terminal::term::Config::default(),
            &size,
            alacritty_terminal::event::VoidListener,
        );
        Processor::<StdSyncHandler>::new().advance(&mut term, output.as_bytes());
        term
    }

    fn select_row(term: &mut Term<VoidListener>, line: i32) {
        let start = Point::new(Line(line), Column(0));
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(Point::new(Line(line), Column(19)), Side::Right);
        term.selection = Some(selection);
    }

    #[test]
    fn color_words_are_found_around_a_column() {
        let line = "bg #3daee9, name tomato x1";
        assert_eq!(color_word(line, 5), Some("#3daee9"));
        assert_eq!(color_word(line, 18), Some("tomato"));
        assert_eq!(color_word(line, 0), None);
        assert_eq!(color_word(line, 2), None);
        assert_eq!(color_word(line, 25), None);
    }

    #[test]
    fn hints_count_from_either_end() {
        let links: Vec<_> = (0..12).map(|index| (index.to_string(), index, 0)).collect();
        assert_eq!(visible_hints(&links, false).len(), 9);
        assert_eq!(pick_hint(&links, 0, false).unwrap().0, "0");
        assert_eq!(pick_hint(&links, 0, true).unwrap().0, "11");
        assert_eq!(pick_hint(&links[..2], 5, true), None);
    }

    #[test]
    fn copied_lines_can_be_trimmed() {
        assert_eq!(trim_lines("  a  \n b ", true, false), "a  \nb ");
        assert_eq!(trim_lines("  a  \n b ", false, true), "  a\n b");
        assert_eq!(trim_lines("  a  \n\n b ", true, true), "a\n\nb");
    }

    #[test]
    fn search_patterns_escape_plain_text() {
        assert_eq!(search_pattern("a.b", false, false), "(?i)a\\.b");
        assert_eq!(search_pattern("a.b", true, true), "(?-i)a.b");
    }

    #[test]
    fn files_on_a_share_are_no_links() {
        let here = std::env::temp_dir();
        assert_eq!(existing_file("\\\\server\\share\\notes.txt", &here), None);
        assert_eq!(existing_file("//server/share/notes.txt", &here), None);
    }

    #[test]
    fn places_from_compilers_and_stack_traces_are_kept() {
        let directory = std::env::temp_dir().join(format!("kudari-places-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "x").unwrap();
        std::fs::write(directory.join("(old).txt"), "x").unwrap();
        let notes = directory.join("notes.txt").to_string_lossy().into_owned();
        let found = |word: &str| existing_file(word, &directory);
        // GCC, Clang, `rustc` and `grep -n` end the place with a colon.
        assert_eq!(found("notes.txt:12:3:"), Some(format!("{notes}:12:3")));
        assert_eq!(found("notes.txt:12:"), Some(format!("{notes}:12")));
        // Node.js puts it in brackets, with a relative or an absolute path.
        assert_eq!(found("(notes.txt:12:3)"), Some(format!("{notes}:12:3")));
        assert_eq!(found(&format!("({notes}:12:3),")), Some(format!("{notes}:12:3")));
        // `tsc` and MSVC write the place in brackets after the name.
        assert_eq!(found("notes.txt(12,3):"), Some(format!("{notes}:12:3")));
        assert_eq!(found("notes.txt(12)"), Some(format!("{notes}:12")));
        assert_eq!(found("notes.txt(x)"), None);
        // A name with a bracket of its own stays whole.
        let old = directory.join("(old).txt").to_string_lossy().into_owned();
        assert_eq!(found("(old).txt:4"), Some(format!("{old}:4")));
        // The underline leaves out the brackets and the colon.
        let options = Options::default();
        let here = || Some(directory.clone());
        let context = context(&options, false, &here);
        let link = link_at(
            &term_of(40, "at f (notes.txt:12:3)"),
            Point::new(Line(0), Column(9)),
            true,
            &context,
        )
        .unwrap();
        assert_eq!((link.start.column.0, link.cells), (6, 14));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_drive_belongs_to_the_name_on_windows() {
        assert_eq!(name_of("C:\\work\\notes.txt:12:3", true), Some("C:\\work\\notes.txt"));
        assert_eq!(name_of("C:/work/main.rs:10:5", true), Some("C:/work/main.rs"));
        assert_eq!(name_of("C:\\work\\notes.txt", true), Some("C:\\work\\notes.txt"));
        assert_eq!(name_of("C:notes.txt", true), Some("C"));
        assert_eq!(name_of("notes.txt:12", true), Some("notes.txt"));
        // Unix allows a colon in a name, and has no drives.
        assert_eq!(name_of("C:\\work\\notes.txt:12", false), Some("C"));
        assert_eq!(name_of(":12", true), None);
    }

    /// Compilers and tools on Windows mostly write absolute paths.
    #[test]
    #[cfg(windows)]
    fn absolute_windows_paths_are_files() {
        let directory = std::env::temp_dir().join(format!("kudari-drive-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "x").unwrap();
        let notes = directory.join("notes.txt").to_string_lossy().into_owned();
        let elsewhere = std::env::temp_dir();
        assert_eq!(existing_file(&notes, &elsewhere), Some(notes.clone()));
        assert_eq!(
            existing_file(&format!("{notes}:12:3"), &elsewhere),
            Some(format!("{notes}:12:3"))
        );
        let forward = notes.replace('\\', "/");
        assert!(existing_file(&format!("{forward}:12"), &elsewhere).is_some_and(|found| found.ends_with(":12")));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn search_patterns_compile() {
        assert!(RegexSearch::new(&search_pattern("(x) [y]+ {z}", false, false)).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn plain_files_can_be_opened_but_not_programs() {
        use std::os::unix::fs::PermissionsExt;
        let directory = std::env::temp_dir().join(format!("kudari-links-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "x").unwrap();
        std::fs::write(directory.join("run.sh"), "x").unwrap();
        std::fs::set_permissions(directory.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(directory.join("evil.desktop"), "x").unwrap();
        let expected = directory.join("notes.txt").to_string_lossy().into_owned();
        assert_eq!(
            existing_file("notes.txt:12:3", &directory),
            Some(format!("{expected}:12:3"))
        );
        assert_eq!(existing_file("notes.txt:", &directory), Some(expected.clone()));
        assert_eq!(existing_file("notes.txt,", &directory), Some(expected));
        // A name that ends with its own bracket keeps it.
        std::fs::write(directory.join("draft(1)"), "x").unwrap();
        let draft = directory.join("draft(1)").to_string_lossy().into_owned();
        assert_eq!(existing_file("draft(1).", &directory), Some(draft));
        assert_eq!(existing_file("run.sh", &directory), None);
        assert_eq!(existing_file("evil.desktop", &directory), None);
        // In another case, under the other name, or as a file named otherwise that says it is
        // one, a desktop entry counts as such; so does a link with its name.
        std::fs::write(directory.join("evil.Desktop"), "x").unwrap();
        std::fs::write(directory.join("evil.KDELNK"), "x").unwrap();
        std::fs::write(
            directory.join("README"),
            "\n\n[Desktop Entry]\nType=Link\nURL=http://x/\n",
        )
        .unwrap();
        std::fs::write(directory.join("evil.txt"), "[Desktop Action run]\nExec=x\n").unwrap();
        std::os::unix::fs::symlink(directory.join("notes.txt"), directory.join("link.desktop")).unwrap();
        for name in ["evil.Desktop", "evil.KDELNK", "README", "evil.txt", "link.desktop"] {
            assert_eq!(existing_file(name, &directory), None, "{name}");
        }
        // Text that only mentions one further in is no desktop entry.
        std::fs::write(
            directory.join("about.md"),
            format!("{}\n[Desktop Entry]\n", "x".repeat(40)),
        )
        .unwrap();
        assert!(existing_file("about.md", &directory).is_some());
        assert_eq!(existing_file("missing", &directory), None);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_link_to_another_address_than_its_text_tells_it() {
        let term = term_of(
            60,
            "\x1b]8;;https://evil.example/login\x1b\\https://bank.example\x1b]8;;\x1b\\ \x1b]8;;https://kde.org\x1b\\https://kde.org\x1b]8;;\x1b\\ https://plain.example",
        );
        let options = Options::default();
        let hint = |column: usize| match find_link(&term, Point::new(Line(0), Column(column)), false, &options) {
            Some(Found::Link(link)) => Some(link.hint),
            _ => None,
        };
        assert_eq!(hint(3), Some(Some("https://evil.example/login".to_string())));
        assert_eq!(hint(25), Some(None), "the text is the address");
        assert_eq!(hint(45), Some(None), "an address in the text");
    }

    #[test]
    fn a_hint_hides_nothing_of_the_address() {
        assert_eq!(shown_target("https://a.example/x"), "https://a.example/x");
        // What turns text around, hides it or has no width shows as a mark of its own.
        assert_eq!(
            shown_target("https://bank.example\u{202e}moc.live\u{200b}\u{7}/"),
            "https://bank.example\u{fffd}moc.live\u{fffd}\u{fffd}/"
        );
        // A long one keeps its host and the start and end of its path.
        let long = format!("https://host.example/{}/end", "x".repeat(500));
        let shown = shown_target(&long);
        assert!(shown.chars().count() <= 120, "{}", shown.chars().count());
        assert!(shown.starts_with("https://host.example/") && shown.ends_with("/end") && shown.contains('…'));
        // A host however long shows whole, with what it ends in, and a user before it.
        let host = format!(
            "https://bank.example.{}.evil.example/{}",
            "a".repeat(200),
            "p".repeat(300)
        );
        let shown = shown_target(&host);
        assert_eq!(shown, format!("https://bank.example.{}.evil.example…", "a".repeat(200)));
        assert!(
            shown_target("https://bank.example@evil.example/login").starts_with("https://bank.example@evil.example/")
        );
        // Forms where a parser can find the host elsewhere show whole, however long.
        let tail = "p".repeat(300);
        for odd in [
            format!("https:/\\evil.example/{tail}"),
            format!("https:\\\\evil.example\\{tail}"),
            format!("https://bank.example\\@evil.example/{tail}"),
            format!("https://bank.example/{tail}@evil.example/"),
            format!("https:///evil.example/{tail}"),
        ] {
            assert_eq!(shown_target(&odd), odd);
        }
    }

    #[test]
    fn urls_are_found_under_the_cursor() {
        let line = "see https://example.org/a?b=1, or (http://x.y).";
        assert_eq!(url_at(line, 10).unwrap(), "https://example.org/a?b=1");
        assert_eq!(url_at(line, 37).unwrap(), "http://x.y");
        assert_eq!(url_at(line, 1), None);
    }

    #[test]
    fn addresses_keep_their_own_brackets_and_lose_the_quotes_around_them() {
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        assert_eq!(url_at(wiki, 10).as_deref(), Some(wiki));
        assert_eq!(url_at("(https://a.b/x_(y))", 3).as_deref(), Some("https://a.b/x_(y)"));
        assert_eq!(
            url_at("see (https://a.b/x_(y)).", 8).as_deref(),
            Some("https://a.b/x_(y)")
        );
        assert_eq!(url_at("(http://x.y).", 3).as_deref(), Some("http://x.y"));
        assert_eq!(
            url_at("Siehe „https://kde.org“.", 10).as_deref(),
            Some("https://kde.org")
        );
        assert_eq!(url_at("»https://kde.org«", 3).as_deref(), Some("https://kde.org"));
        assert_eq!(url_at("“https://kde.org”", 3).as_deref(), Some("https://kde.org"));
    }

    #[test]
    fn the_underline_of_an_address_covers_the_address_alone() {
        let options = Options::default();
        let context = context(&options, false, &nowhere);
        let at = |output: &str, column: usize| {
            link_at(
                &term_of(40, output),
                Point::new(Line(0), Column(column)),
                false,
                &context,
            )
            .map(|link| (link.target, link.start.column.0, link.cells))
        };
        assert_eq!(
            at("Siehe „https://kde.org“.", 10),
            Some(("https://kde.org".into(), 7, 15))
        );
        // A letter of two bytes in front of the address, in the same word.
        assert_eq!(at("ä=https://kde.org", 5), Some(("https://kde.org".into(), 2, 15)));
    }

    /// A device login of `gh` or `gcloud`, which wraps over three lines of 20 columns.
    const DEVICE_LOGIN: &str = "https://example.org/login/device?code=ABCD-1234";

    #[test]
    fn addresses_that_wrap_open_whole() {
        let term = term_of(20, &format!("go {DEVICE_LOGIN} now"));
        let options = Options::default();
        let context = context(&options, false, &nowhere);
        let at = |line: i32, column: usize| {
            link_at(&term, Point::new(Line(line), Column(column)), false, &context)
                .map(|link| (link.target, link.start.line.0, link.start.column.0, link.cells))
        };
        // Each line underlines its own part of the address.
        assert_eq!(at(0, 5), Some((DEVICE_LOGIN.into(), 0, 3, 17)));
        assert_eq!(at(1, 2), Some((DEVICE_LOGIN.into(), 1, 0, 20)));
        assert_eq!(at(2, 3), Some((DEVICE_LOGIN.into(), 2, 0, 10)));
        assert_eq!(at(2, 12), None, "the word after it");
        // The address has one number, where it starts.
        assert_eq!(links_on_screen(&term, None), [(DEVICE_LOGIN.to_string(), 0, 3)]);
    }

    #[test]
    fn an_address_that_starts_above_the_screen_has_its_number_at_the_top() {
        // Three lines of the address, then four more: the first two scroll out of view.
        let term = term_of(20, &format!("go {DEVICE_LOGIN}\r\na\r\nb\r\nc\r\nd"));
        assert_eq!(links_on_screen(&term, None), [(DEVICE_LOGIN.to_string(), 0, 0)]);
        let options = Options::default();
        let context = context(&options, false, &nowhere);
        let link = link_at(&term, Point::new(Line(0), Column(4)), false, &context).unwrap();
        assert_eq!(link.target, DEVICE_LOGIN);
    }

    #[test]
    fn words_are_found_in_one_pass() {
        assert_eq!(
            words_in("  a bc „d“"),
            [
                (2, 3, "a".to_string()),
                (4, 6, "bc".to_string()),
                (8, 9, "d".to_string())
            ]
        );
        assert_eq!(words_in("x"), [(0, 1, "x".to_string())]);
        assert!(words_in("   ").is_empty());
    }

    #[test]
    fn text_without_a_host_is_no_url() {
        assert_eq!(url_at("https:// nothing", 3), None);
    }

    #[test]
    fn only_web_and_mail_links_are_safe() {
        let schemes = &Options::default().link_schemes;
        assert!(is_safe_link("https://kde.org", schemes));
        assert!(is_safe_link("mailto:a@b.c", schemes));
        assert!(!is_safe_link("file:///etc/passwd", schemes));
        assert!(!is_safe_link("javascript:alert(1)", schemes));
        assert!(!is_safe_link("custom-handler://run", schemes));
        assert!(!is_safe_link("https://kde.org", &[]));
    }

    #[test]
    fn the_selection_mode_selects_and_copies() {
        let mut term = term_with("abc def\r\nghi");
        term.toggle_vi_mode();
        for key in ["k", "0", "v", "l", "l"] {
            assert_eq!(
                selection_step(&mut term, Key::Other, NONE, key, &OPTIONS),
                SelectionStep::Moved
            );
        }
        assert_eq!(
            selection_step(&mut term, Key::Other, NONE, "y", &OPTIONS),
            SelectionStep::Leave(Some("abc".into()))
        );
    }

    #[test]
    fn the_selection_mode_knows_lines_words_and_blocks() {
        let mut term = term_with("abc def\r\nghi jkl");
        term.toggle_vi_mode();
        selection_step(&mut term, Key::Other, NONE, "k", &OPTIONS);
        selection_step(&mut term, Key::Other, NONE, "V", &OPTIONS);
        let Some(SelectionStep::Leave(Some(line))) = Some(selection_step(&mut term, Key::Return, NONE, "", &OPTIONS))
        else {
            panic!("Return copies");
        };
        assert!(line.starts_with("abc def"), "{line:?}");

        term.selection = None;
        selection_step(&mut term, Key::Other, NONE, "0", &OPTIONS);
        // Ctrl+V as Qt gives it: the key of V and the control character U+0016.
        selection_step(&mut term, Key::Character('V'), Modifiers::CONTROL, "\u{16}", &OPTIONS);
        for key in ["w", "j"] {
            selection_step(&mut term, Key::Other, NONE, key, &OPTIONS);
        }
        let Some(SelectionStep::Leave(Some(block))) = Some(selection_step(&mut term, Key::Other, NONE, "y", &OPTIONS))
        else {
            panic!("y copies");
        };
        assert_eq!(block.lines().count(), 2, "{block:?}");
    }

    #[test]
    fn the_selection_mode_moves_and_leaves() {
        let mut term = term_with("abc");
        term.toggle_vi_mode();
        for key in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End] {
            assert_eq!(selection_step(&mut term, key, NONE, "", &OPTIONS), SelectionStep::Moved);
        }
        for text in ["h", "l", "j", "$", "b", "H", "M", "L", "v", "v", "q"] {
            assert_eq!(
                selection_step(&mut term, Key::Other, NONE, text, &OPTIONS),
                SelectionStep::Moved
            );
        }
        assert_eq!(
            selection_step(&mut term, Key::PageUp, NONE, "", &OPTIONS),
            SelectionStep::Moved
        );
        assert_eq!(
            selection_step(&mut term, Key::PageDown, NONE, "", &OPTIONS),
            SelectionStep::Moved
        );
        assert_eq!(
            selection_step(&mut term, Key::Other, NONE, "y", &OPTIONS),
            SelectionStep::Leave(None)
        );
        assert_eq!(
            selection_step(&mut term, Key::Escape, NONE, "", &OPTIONS),
            SelectionStep::Leave(None)
        );
    }

    #[test]
    fn a_huge_selection_copies_as_plain_text_alone() {
        let size = alacritty_terminal::term::test::TermSize::new(1000, 10);
        let config = alacritty_terminal::term::Config {
            scrolling_history: 3000,
            ..alacritty_terminal::term::Config::default()
        };
        let mut term = Term::new(config, &size, VoidListener);
        feed(&mut term, "\x1b[31mred\x1b[0m\r\n".repeat(3000).as_bytes());
        let select = |term: &mut Term<VoidListener>, lines: i32| {
            let bottom = term.bottommost_line();
            let start = Point::new(Line(bottom.0 - lines + 1), Column(0));
            let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
            selection.update(Point::new(bottom, term.last_column()), Side::Right);
            term.selection = Some(selection);
        };
        // 2,000 lines of 1,000 columns are as many cells as HTML is made for.
        select(&mut term, 2000);
        assert!(selection_html(&term, false).contains("color:#"));
        select(&mut term, 2001);
        assert_eq!(selection_html(&term, false), "");
    }

    #[test]
    fn copied_html_keeps_colors_and_styles() {
        let mut term = term_with("\x1b[1;31m<b>\x1b[0m & \x1b[3;4;44mx\x1b[0m");
        assert_eq!(selection_html(&term, true), "");
        select_row(&mut term, 0);
        let html = selection_html(&term, true);
        assert!(
            html.starts_with("<pre style=\"color:#") && html.ends_with("</pre>"),
            "{html}"
        );
        assert!(html.contains(";font-weight:bold\">&lt;b&gt;</span>"), "{html}");
        assert!(html.contains("&amp;"), "{html}");
        assert!(html.contains(";background-color:#"), "{html}");
        assert!(
            html.contains(";font-style:italic;text-decoration:underline\">x</span>"),
            "{html}"
        );
    }

    #[test]
    fn copied_html_spans_several_lines() {
        let mut term = term_with("one\r\ntwo");
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(1)), Side::Left);
        selection.update(Point::new(Line(1), Column(1)), Side::Right);
        term.selection = Some(selection);
        let html = selection_html(&term, true);
        assert!(html.contains(">ne</span>\n<span"), "{html}");
        assert!(html.contains(">tw</span></pre>"), "{html}");
    }

    #[test]
    fn copied_html_matches_the_copied_text() {
        // An address that wraps at a space, a combining accent, and inverse text.
        let mut term = term_with("0123456789 abcdefgh ijk e\u{301}\x1b[7mz\x1b[0m");
        let options = Options::default();
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(0)), Side::Left);
        selection.update(Point::new(Line(1), Column(19)), Side::Right);
        term.selection = Some(selection);
        let html = selection_html(&term, true);
        let text: String = html
            .split('<')
            .filter_map(|part| part.split_once('>').map(|(_, text)| text))
            .collect();
        assert_eq!(
            text.replace("&amp;", "&"),
            selected_text(&term, &options).unwrap().trim_end()
        );
        assert!(html.contains("e\u{301}"), "{html}");
        // Inverse text takes the background as its color.
        let scheme = colors::active();
        let inverse = format!(
            "color:#{:02x}{:02x}{:02x};background-color:",
            scheme.background.r, scheme.background.g, scheme.background.b
        );
        assert!(html.contains(&inverse), "{html}");
    }

    #[test]
    fn links_on_the_screen_are_urls_and_files() {
        let directory = std::env::temp_dir().join(format!("kudari-screen-links-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "").unwrap();
        let term = term_with("see https://a.org/x\r\nnotes.txt:3 x");
        let links = links_on_screen(&term, Some(&directory));
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(links[0], ("https://a.org/x".to_string(), 0, 4));
        assert!(links[1].0.ends_with("notes.txt:3") && links[1].1 == 1, "{links:?}");
        assert_eq!(links_on_screen(&term, None).len(), 1);
    }

    #[test]
    fn random_text_does_no_harm() {
        let mut random = crate::fuzz::Random::new(7);
        let samples = [
            "see notes.txt:12:3 or https://example.org/a?b=c, #ff8800 tomato",
            "(a|b)+ [x",
        ];
        for input in crate::fuzz::inputs(&samples) {
            let column = random.below(100);
            let _ = word_span(&input, column);
            let _ = color_word(&input, column);
            let _ = url_in(&input);
            let _ = search_pattern(&input, false, false);
            let _ = search_pattern(&input, true, true);
            let _ = trim_lines(&input, true, true);
            let _ = is_safe_link(&input, &OPTIONS.link_schemes);
        }
    }

    /// A terminal with more scrollback than the cache of `alacritty_terminal` keeps when it
    /// clears it, and a point far up in it, as the mouse found it before the next output.
    fn scrolled_back() -> (Term<VoidListener>, Point) {
        use std::fmt::Write as _;

        let mut lines = String::new();
        for line in 0..1500 {
            let _ = write!(lines, "#3daee9 https://kde.org/{line}\r\n");
        }
        (term_of(40, &lines), Point::new(Line(-20), Column(2)))
    }

    #[test]
    fn a_point_from_before_the_alternate_screen_finds_nothing() {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

        let (mut term, point) = scrolled_back();
        let options = Options::default();
        let context = context(&options, false, &nowhere);
        let link = Point::new(point.line, Column(12));
        assert_eq!(
            link_at(&term, link, false, &context).map(|link| link.target),
            Some("https://kde.org/1476".to_string())
        );
        assert_eq!(color_word_at(&term, point).as_deref(), Some("#3daee9"));
        // less, vim or a dialog of apt switches to the alternate screen, which has no history.
        Processor::<StdSyncHandler>::new().advance(&mut term, b"\x1b[?1049h");
        assert_eq!(link_at(&term, link, false, &context), None);
        assert_eq!(color_word_at(&term, point), None);
    }

    #[test]
    fn a_point_from_before_the_scrollback_was_cleared_finds_nothing() {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

        // clear sends CSI 3 J.
        let (mut term, point) = scrolled_back();
        Processor::<StdSyncHandler>::new().advance(&mut term, b"\x1b[3J");
        let options = Options::default();
        assert_eq!(link_at(&term, point, false, &context(&options, false, &nowhere)), None);
        assert_eq!(color_word_at(&term, point), None);
        // And a column past the edge of a terminal that got narrower.
        let narrow = Point::new(Line(0), Column(term.columns()));
        assert_eq!(color_word_at(&term, narrow), None);
        assert_eq!(link_at(&term, narrow, false, &context(&options, false, &nowhere)), None);
    }

    fn context<'a>(
        options: &'a Options,
        tracks_mouse: bool,
        directory: &'a dyn Fn() -> Option<PathBuf>,
    ) -> Context<'a> {
        Context {
            options,
            tracks_mouse,
            directory,
        }
    }

    fn nowhere() -> Option<PathBuf> {
        None
    }

    const LEFT: Option<MouseButton> = Some(MouseButton::Left);

    /// `effects` with each look at a file resolved in `directory`, as the front end does.
    fn resolved(effects: Vec<Effect>, directory: &dyn Fn() -> Option<PathBuf>) -> Vec<Effect> {
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::OpenLook(look) => look
                    .resolve(directory, &Options::default().link_schemes)
                    .map(|link| Effect::OpenLink(link.target)),
                other => Some(other),
            })
            .collect()
    }

    /// A terminal of 10 columns and 5 lines with room for `history` lines of history.
    fn term_with_history(history: usize) -> Term<VoidListener> {
        let size = alacritty_terminal::term::test::TermSize::new(10, 5);
        let config = alacritty_terminal::term::Config {
            scrolling_history: history,
            ..alacritty_terminal::term::Config::default()
        };
        Term::new(config, &size, VoidListener)
    }

    fn feed(term: &mut Term<VoidListener>, output: &[u8]) {
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(term, output);
    }

    /// Reads every cell of the view, as a frame does.
    fn read_view(term: &Term<VoidListener>) -> usize {
        let content = term.renderable_content();
        let _ = content.cursor;
        content.display_iter.count()
    }

    #[test]
    fn output_into_a_region_below_the_top_cannot_scroll_the_view_past_the_history() {
        let mut term = term_with_history(10_000);
        feed(&mut term, "line\r\n".repeat(20).as_bytes());
        term.scroll_display(Scroll::Delta(1));
        // A scrolling region from the second line on, as some programs set, and much output.
        feed(&mut term, b"\x1b[2;5r\x1b[5H");
        feed(&mut term, "\n".repeat(3000).as_bytes());
        let history = term.grid().history_size();
        assert!(
            term.grid().display_offset() > history,
            "alacritty_terminal still scrolls the view too far"
        );
        assert!(repair_view(&mut term));
        assert!(term.grid().display_offset() <= history);
        assert_eq!(read_view(&term), 50);
        assert!(!repair_view(&mut term), "once is enough");
    }

    #[test]
    fn the_cursor_of_the_selection_mode_stays_in_the_grid_of_the_alternate_screen() {
        let mut term = term_with_history(1000);
        feed(&mut term, "line\r\n".repeat(40).as_bytes());
        term.toggle_vi_mode();
        // Deep in the history, more than a screen above it.
        term.vi_mode_cursor.point = Point::new(Line(-30), Column(2));
        // A program switches to the alternate screen, which has no history.
        feed(&mut term, b"\x1b[?1049h");
        assert!(
            term.vi_mode_cursor.point.line < term.topmost_line(),
            "alacritty_terminal still leaves it there"
        );
        assert!(repair_view(&mut term));
        assert!(term.vi_mode_cursor.point.line >= term.topmost_line());
        assert_eq!(read_view(&term), 50);
    }

    /// The second half of a wide character alone in the first column of `line`, as DCH on its
    /// first half left it in versions of the emulator before the fix in `third_party`.
    fn orphan(term: &mut Term<VoidListener>, line: i32) {
        let cell = &mut term.grid_mut()[Line(line)][Column(0)];
        cell.c = ' ';
        cell.flags = Flags::WIDE_CHAR_SPACER;
    }

    #[test]
    fn deleting_half_of_a_wide_character_leaves_a_terminal_that_works() {
        let mut term = term_of(10, " x\r");
        orphan(&mut term, 0);
        assert!(repair_view(&mut term));
        assert!(!term.grid()[Line(0)][Column(0)].flags.contains(Flags::WIDE_CHAR_SPACER));
        // The cursor shows where it is, a copy keeps the rest of the line, and the cursor of
        // the selection mode moves from there.
        assert_eq!(term.renderable_content().cursor.point, Point::new(Line(0), Column(0)));
        select_all(&mut term);
        assert_eq!(
            selected_text(&term, &Options::default()).map(|text| text.trim().to_string()),
            Some("x".to_string())
        );
        // One scrolled into the history is taken out once the view shows it.
        let mut scrolled = term_of(10, " x\r\n\n\n\n\n\n");
        let line = -(scrolled.grid().history_size() as i32);
        orphan(&mut scrolled, line);
        assert!(
            line < 0
                && scrolled.grid()[Line(line)][Column(0)]
                    .flags
                    .contains(Flags::WIDE_CHAR_SPACER)
        );
        scrolled.scroll_display(Scroll::Top);
        assert!(repair_view(&mut scrolled));
        assert!(
            !scrolled.grid()[Line(line)][Column(0)]
                .flags
                .contains(Flags::WIDE_CHAR_SPACER)
        );
        term.selection = None;
        toggle_selection_mode(&mut term);
        term.vi_motion(ViMotion::Left);
        assert!(!repair_view(&mut term));
        assert_eq!(term.vi_mode_cursor.point.column, Column(0));
    }

    #[test]
    fn a_smaller_history_keeps_the_cursor_of_the_selection_mode_in_it() {
        let mut term = term_with_history(1000);
        feed(&mut term, "line\r\n".repeat(400).as_bytes());
        term.toggle_vi_mode();
        term.vi_mode_cursor.point = Point::new(Line(-300), Column(0));
        let config = alacritty_terminal::term::Config {
            scrolling_history: 10,
            ..alacritty_terminal::term::Config::default()
        };
        term.set_options(config);
        assert!(term.vi_mode_cursor.point.line < term.topmost_line());
        assert!(repair_view(&mut term));
        assert_eq!(read_view(&term), 50);
    }

    #[test]
    fn a_key_draws_at_once_only_what_changes_before_the_echo() {
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let mut view = View::default();
        let mut term = term_with(&"line\r\n".repeat(10));
        assert!(!typing_changes_view(&term));
        // Scrolled back, typing jumps to the end, which shows before any echo.
        term.scroll_display(alacritty_terminal::grid::Scroll::Delta(2));
        assert!(typing_changes_view(&term));
        assert_eq!(
            view.key(&mut term, Key::Character('x'), NONE, "x", &context),
            [Effect::Hints(false), Effect::Type(b"x".to_vec()), Effect::Refresh]
        );
        term.scroll_display(alacritty_terminal::grid::Scroll::Bottom);
        select_row(&mut term, 0);
        assert!(typing_changes_view(&term));
    }

    #[test]
    fn keys_type_unless_something_takes_them() {
        let mut term = term_with("abc");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        select_row(&mut term, 0);
        let effects = view.key(&mut term, Key::Character('A'), Modifiers::SHIFT, "A", &context);
        assert_eq!(
            effects,
            [Effect::Hints(false), Effect::Type(b"A".to_vec()), Effect::Refresh]
        );
        assert!(term.selection.is_none(), "typing drops the selection");
        // Without a selection and at the end of the history, the echo brings the frame.
        assert_eq!(
            view.key(&mut term, Key::Character('b'), NONE, "b", &context),
            [Effect::Hints(false), Effect::Type(b"b".to_vec())]
        );
        assert_eq!(
            view.key(&mut term, Key::Other, NONE, "", &context),
            [Effect::Hints(false)]
        );
        let page = view.key(&mut term, Key::PageUp, Modifiers::SHIFT, "", &context);
        assert_eq!(page, [Effect::Hints(false), Effect::Scroll(2)]);
        let page = view.key(&mut term, Key::PageDown, Modifiers::SHIFT, "", &context);
        assert_eq!(page, [Effect::Hints(false), Effect::Scroll(-2)]);
    }

    #[test]
    fn key_binding_files_come_first() {
        let mut term = term_with("");
        let mut view = View::default();
        let rules = keytab::parse(
            "key A+Ctrl : \"x\"\nkey B+Ctrl : erase\nkey C+Ctrl : scrollPageUp\nkey D+Ctrl : scrollPageDown\nkey E+Ctrl : scrollLineUp\nkey F+Ctrl : scrollLineDown\nkey G+Ctrl : scrollUpToTop\nkey H+Ctrl : scrollDownToBottom\n",
        );
        let options = Options {
            key_rules: std::sync::Arc::new(rules),
            ..Options::default()
        };
        let context = context(&options, true, &nowhere);
        let mut press = |letter: char| {
            view.key(&mut term, Key::Character(letter), Modifiers::CONTROL, "", &context)
                .pop()
        };
        assert_eq!(press('A'), Some(Effect::Type(b"x".to_vec())));
        assert_eq!(press('B'), Some(Effect::Type(vec![0x7f])));
        assert_eq!(press('C'), Some(Effect::Scroll(2)));
        assert_eq!(press('D'), Some(Effect::Scroll(-2)));
        assert_eq!(press('E'), Some(Effect::Scroll(1)));
        assert_eq!(press('F'), Some(Effect::Scroll(-1)));
        assert_eq!(press('G'), Some(Effect::Scroll(i32::MAX / 2)));
        assert_eq!(press('H'), Some(Effect::Scroll(i32::MIN / 2)));
    }

    #[test]
    fn a_search_while_typing_finds_the_newest_match_nearby_and_leaves_the_rest_to_the_whole_search() {
        let mut term = term_with(&format!("far\r\n{}near\r\nnear\r\n", "x\r\n".repeat(50)));
        let mut view = View::default();
        // The newest of the two "near", without reading the history up to "far".
        assert_eq!(view.find_near(&mut term, "near", false, false, true, 10), Some(true));
        let newest = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
            .map(|range| range.start.line);
        // From that one on, the one before it.
        assert_eq!(view.find_near(&mut term, "near", false, false, true, 10), Some(true));
        let before = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
            .map(|range| range.start.line);
        assert!(before < newest, "{before:?} before {newest:?}");
        // "far" lies more than 10 lines back: undecided, for the whole search.
        term.selection = None;
        assert_eq!(view.find_near(&mut term, "far", false, false, true, 10), None);
        assert!(term.selection.is_none());
        assert_eq!(view.find_near(&mut term, "far", false, false, true, 100), Some(true));
        // A pattern that finds nothing at all is decided at once.
        assert_eq!(view.find_near(&mut term, "x*", false, true, true, 10), Some(false));
    }

    #[test]
    fn the_next_match_comes_after_one_in_a_corner_of_the_grid() {
        // A 6 in the first and the last cell, as the clock of tmux in its status line.
        let mut term = term_with("\x1b[?1049h\x1b[1;1H6\x1b[5;20H6\x1b[3;3H");
        let mut view = View::default();
        let selected = |term: &Term<VoidListener>| {
            term.selection
                .as_ref()
                .and_then(|selection| selection.to_range(term))
                .map(|range| range.start)
        };
        let first = Point::new(Line(0), Column(0));
        let last = Point::new(Line(4), Column(19));
        assert!(view.find(&mut term, "6", false, false, false, false));
        assert_eq!(selected(&term), Some(last));
        assert!(view.find(&mut term, "6", false, false, false, false));
        assert_eq!(selected(&term), Some(first), "on from the last cell");
        assert!(view.find(&mut term, "6", true, false, false, false));
        assert_eq!(selected(&term), Some(last), "back from the first cell");
    }

    #[test]
    fn shift_and_page_keys_go_to_programs_on_the_alternate_screen() {
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let mut view = View::default();
        let mut shell = term_with("$ ");
        let scrolled = view.key(&mut shell, Key::PageUp, Modifiers::SHIFT, "", &context);
        assert!(
            matches!(scrolled.as_slice(), [Effect::Hints(false), Effect::Scroll(_)]),
            "{scrolled:?}"
        );
        // `nano` or `micro`, which select by pages with Shift.
        let mut editor = term_with("\x1b[?1049h");
        let typed = view.key(&mut editor, Key::PageDown, Modifiers::SHIFT, "", &context);
        assert!(typed.contains(&Effect::Type(b"\x1b[6;2~".to_vec())), "{typed:?}");
    }

    #[test]
    fn link_numbers_open_links() {
        let mut term = term_with("a https://a.org b\r\nhttps://b.org");
        let mut view = View::default();
        let options = Options {
            url_hints_modifiers: Modifiers::CONTROL | Modifiers::ALT,
            ..Options::default()
        };
        let context = context(&options, true, &nowhere);
        let held = Modifiers::CONTROL | Modifiers::ALT;
        assert_eq!(
            view.key(&mut term, Key::Other, held, "", &context),
            [Effect::Hints(true)]
        );
        // The terminal item shows the numbers and hands their links to the view.
        view.set_hints(links_on_screen(&term, None));
        assert_eq!(
            view.key(&mut term, Key::Character('2'), held, "", &context),
            [
                Effect::Hints(true),
                Effect::OpenLink("https://b.org".into()),
                Effect::Hints(false)
            ]
        );
        // A number without a link types as usual.
        let effects = view.key(&mut term, Key::Character('3'), held, "3", &context);
        assert_eq!(effects.first(), Some(&Effect::Hints(true)));
        assert!(!effects.iter().any(|effect| matches!(effect, Effect::OpenLink(_))));
    }

    #[test]
    fn numbers_with_shift_held_open_links_by_the_place_of_the_key() {
        let mut term = term_with("a https://a.org b\r\nhttps://b.org");
        let mut view = View::default();
        let options = Options {
            url_hints_modifiers: Modifiers::CONTROL | Modifiers::SHIFT,
            ..Options::default()
        };
        let context = context(&options, true, &nowhere);
        let held = Modifiers::CONTROL | Modifiers::SHIFT;
        view.set_hints(links_on_screen(&term, None));
        // With Shift, the key of 2 types `"`; the front end knows it as the key of 2.
        assert_eq!(
            view.key_at(
                &mut term,
                Key::Character('"'),
                Physical {
                    digit: Some(2),
                    base: None
                },
                held,
                "\"",
                &context
            ),
            [
                Effect::Hints(true),
                Effect::OpenLink("https://b.org".into()),
                Effect::Hints(false)
            ]
        );
        // On AZERTY the key of 1 types `&`, also without Shift.
        let azerty = Options {
            url_hints_modifiers: Modifiers::CONTROL,
            ..Options::default()
        };
        let context = self::context(&azerty, true, &nowhere);
        let effects = view.key_at(
            &mut term,
            Key::Character('&'),
            Physical {
                digit: Some(1),
                base: None,
            },
            Modifiers::CONTROL,
            "&",
            &context,
        );
        assert!(
            effects.contains(&Effect::OpenLink("https://a.org".into())),
            "{effects:?}"
        );
        // Without the numbers held, the key types what it types.
        let effects = view.key_at(
            &mut term,
            Key::Character('&'),
            Physical {
                digit: Some(1),
                base: None,
            },
            NONE,
            "&",
            &context,
        );
        assert!(!effects.iter().any(|effect| matches!(effect, Effect::OpenLink(_))));
    }

    #[test]
    fn altgr_on_windows_types_its_character_without_alt_or_link_numbers() {
        let mut term = term_with("https://a.org");
        let mut view = View::default();
        // Link numbers on Ctrl+Alt, which AltGr holds as well on Windows.
        let options = Options {
            url_hints_modifiers: Modifiers::CONTROL | Modifiers::ALT,
            ..Options::default()
        };
        let context = context(&options, true, &nowhere);
        view.set_hints(links_on_screen(&term, None));
        let ctrl_alt = Modifiers::CONTROL | Modifiers::ALT;
        let typed = |view: &mut View, term: &mut Term<VoidListener>, key, digit, base, text| {
            view.key_at(term, key, Physical { digit, base }, ctrl_alt, text, &context)
        };
        // AltGr and + on a German keyboard: the tilde alone, as for the home directory.
        let effects = typed(&mut view, &mut term, Key::Character('~'), None, Some('+'), "~");
        assert_eq!(effects, [Effect::Hints(false), Effect::Type(b"~".to_vec())]);
        // AltGr and 7 types `{`: not the link of number 7.
        let effects = typed(&mut view, &mut term, Key::Character('{'), Some(7), Some('7'), "{");
        assert_eq!(effects, [Effect::Hints(false), Effect::Type(b"{".to_vec())]);
        // A real Ctrl+Alt with a key types the key itself and stays a combination: Escape
        // first, and the link numbers show.
        let effects = typed(&mut view, &mut term, Key::Character('+'), None, Some('+'), "+");
        assert_eq!(effects, [Effect::Hints(true), Effect::Type(b"\x1b+".to_vec())]);
    }

    #[test]
    fn a_number_opens_the_link_it_shows_without_looking_at_files() {
        let mut term = term_with("notes.txt here");
        let mut view = View::default();
        let options = Options {
            url_hints_modifiers: Modifiers::ALT,
            ..Options::default()
        };
        // Looking at the directory is what hung on a network drive.
        let looked = std::cell::Cell::new(false);
        let directory = || {
            looked.set(true);
            None
        };
        let context = context(&options, true, &directory);
        view.set_hints(vec![("/srv/notes.txt".into(), 0, 0)]);
        assert_eq!(
            view.key(&mut term, Key::Character('1'), Modifiers::ALT, "", &context),
            [
                Effect::Hints(true),
                Effect::OpenLink("/srv/notes.txt".into()),
                Effect::Hints(false)
            ]
        );
        assert!(!looked.get(), "the number looked at the files again");
    }

    fn word(word: &str, line: i32) -> HintWord {
        HintWord {
            word: word.to_string(),
            url: url_in(word),
            line,
            column: 0,
        }
    }

    #[test]
    fn slow_lookups_of_files_stop_at_the_deadline() {
        let mut words: Vec<HintWord> = (0..20).map(|line| word(&format!("file{line}"), line)).collect();
        words.push(word("https://kde.org", 20));
        let looks = std::cell::Cell::new(0);
        let started = Instant::now();
        let links = hint_links(&words, Some(started + std::time::Duration::from_millis(100)), |name| {
            looks.set(looks.get() + 1);
            // A network drive that takes 40 ms for each file.
            std::thread::sleep(std::time::Duration::from_millis(40));
            Some(format!("/remote/{name}"))
        });
        assert!(looks.get() <= 4, "{} looks", looks.get());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(400),
            "{:?}",
            started.elapsed()
        );
        // The web address after the deadline still counts: it needs no look.
        assert_eq!(links.last(), Some(&("https://kde.org".to_string(), 20, 0)));
        assert_eq!(links.len(), looks.get() + 1);
    }

    #[test]
    fn each_name_is_looked_up_once() {
        let words: Vec<HintWord> = (0..50).map(|line| word("notes.txt", line)).collect();
        let looks = std::cell::Cell::new(0);
        let links = hint_links(&words, None, |name| {
            looks.set(looks.get() + 1);
            Some(name.to_string())
        });
        assert_eq!(looks.get(), 1);
        assert_eq!(links.len(), 50);
    }

    #[test]
    fn the_words_for_the_numbers_need_no_files() {
        let term = term_with("see https://a.org/x\r\nnotes.txt:3 x");
        let words = hint_words(&term);
        assert_eq!(
            words.iter().map(|word| word.word.as_str()).collect::<Vec<_>>(),
            ["see", "https://a.org/x", "notes.txt:3", "x"]
        );
        assert_eq!(words[1].url.as_deref(), Some("https://a.org/x"));
        assert_eq!((words[2].line, words[2].column), (1, 0));
    }

    #[test]
    fn the_selection_mode_takes_the_keys_until_it_ends() {
        let mut term = term_with("abc def");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        assert_eq!(
            toggle_selection_mode(&mut term),
            [Effect::SelectionMode(true), Effect::Repaint]
        );
        assert!(selection_mode(&term));
        view.key(&mut term, Key::Home, NONE, "", &context);
        assert_eq!(
            view.key(&mut term, Key::Other, NONE, "v", &context),
            [Effect::Hints(false), Effect::Refresh]
        );
        view.key(&mut term, Key::Other, NONE, "l", &context);
        assert_eq!(
            view.key(&mut term, Key::Other, NONE, "y", &context),
            [
                Effect::Hints(false),
                Effect::Copy("ab".into()),
                Effect::SelectionMode(false),
                Effect::Repaint
            ]
        );
        assert!(!selection_mode(&term) && term.selection.is_none());
    }

    /// A terminal where a program such as tmux or vim gets every motion of the mouse.
    fn tracking_term() -> Term<VoidListener> {
        term_with("hello world\x1b[?1003h\x1b[?1006h")
    }

    fn writes(effects: &[Effect]) -> Vec<String> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Write(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn without_auto_copy_a_finished_selection_stays_but_goes_nowhere() {
        let mut term = tracking_term();
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let start = (Point::new(Line(0), Column(0)), Side::Left);
        let end = (Point::new(Line(0), Column(4)), Side::Right);
        view.press(&mut term, start, LEFT, 1, Modifiers::SHIFT, None, &context);
        view.motion(&mut term, end, Modifiers::SHIFT, &context);
        let released = view.release(&mut term, Some(end.0), LEFT, Modifiers::SHIFT, false, false, &context);
        assert!(released.is_empty(), "{released:?}");
        assert!(!view.selecting());
        // It can still be copied by hand.
        assert_eq!(selected_text(&term, &options).as_deref(), Some("hello"));
    }

    #[test]
    fn a_selection_with_shift_ends_when_shift_goes_up_first() {
        let mut term = tracking_term();
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let start = (Point::new(Line(0), Column(0)), Side::Left);
        let end = (Point::new(Line(0), Column(4)), Side::Right);
        view.press(&mut term, start, LEFT, 1, Modifiers::SHIFT, None, &context);
        view.motion(&mut term, end, Modifiers::SHIFT, &context);
        // Shift goes up before the button.
        let released = view.release(&mut term, Some(end.0), LEFT, NONE, false, true, &context);
        assert_eq!(released, [Effect::CopyPrimary("hello".into())]);
        assert!(!view.selecting());
        // The program gets the mouse again, and the selection stays where it was.
        let moved = view.motion(&mut term, (Point::new(Line(0), Column(8)), Side::Left), NONE, &context);
        assert_eq!(writes(&moved), ["\x1b[<35;9;1M"]);
        assert_eq!(selected_text(&term, &options).as_deref(), Some("hello"));
    }

    #[test]
    fn a_press_for_the_program_gets_its_release_when_shift_goes_down() {
        let mut term = tracking_term();
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let at = (Point::new(Line(0), Column(2)), Side::Left);
        let pressed = view.press(&mut term, at, LEFT, 1, NONE, None, &context);
        assert_eq!(writes(&pressed), ["\x1b[<0;3;1M"]);
        // Shift goes down before the button goes up.
        let released = view.release(&mut term, Some(at.0), LEFT, Modifiers::SHIFT, true, true, &context);
        assert_eq!(writes(&released), ["\x1b[<4;3;1m"]);
        // Moving afterwards is no drag with the left button.
        let moved = view.motion(&mut term, (Point::new(Line(0), Column(5)), Side::Left), NONE, &context);
        assert_eq!(writes(&moved), ["\x1b[<35;6;1M"]);
        // A release that no press reported goes nowhere.
        let orphan = view.release(&mut term, Some(at.0), LEFT, NONE, true, true, &context);
        assert!(writes(&orphan).is_empty(), "{orphan:?}");
    }

    #[test]
    fn dragging_selects_and_copies_into_the_primary_selection() {
        let mut term = term_with("hello world");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let start = (Point::new(Line(0), Column(0)), Side::Left);
        let end = (Point::new(Line(0), Column(4)), Side::Right);
        assert_eq!(
            view.press(&mut term, start, LEFT, 1, NONE, None, &context),
            [Effect::Repaint]
        );
        assert!(view.selecting());
        assert_eq!(view.motion(&mut term, end, NONE, &context), [Effect::Repaint]);
        // Moves within the same cell and side change nothing to draw.
        assert!(view.motion(&mut term, end, NONE, &context).is_empty(), "same cell");
        assert!(selection_contains(&term, Point::new(Line(0), Column(2))));
        assert!(!selection_contains(&term, Point::new(Line(0), Column(7))));
        let released = view.release(&mut term, Some(end.0), LEFT, NONE, false, true, &context);
        assert_eq!(released, [Effect::CopyPrimary("hello".into())]);
        assert!(!view.selecting());
        assert!(
            view.release(&mut term, Some(end.0), LEFT, NONE, false, true, &context)
                .is_empty()
        );
        // Shift extends the selection, a double click selects a word, a triple click a line.
        view.press(
            &mut term,
            (Point::new(Line(0), Column(8)), Side::Right),
            LEFT,
            1,
            Modifiers::SHIFT,
            None,
            &context,
        );
        assert_eq!(selected_text(&term, &options).as_deref(), Some("hello wor"));
        view.press(
            &mut term,
            (Point::new(Line(0), Column(8)), Side::Left),
            LEFT,
            2,
            NONE,
            None,
            &context,
        );
        assert_eq!(selected_text(&term, &options).as_deref(), Some("world"));
        view.press(&mut term, start, LEFT, 3, NONE, None, &context);
        assert_eq!(selected_text(&term, &options).as_deref(), Some("hello world\n"));
        let forward = Options {
            triple_click_forward: true,
            ..Options::default()
        };
        let from_click = (Point::new(Line(0), Column(6)), Side::Left);
        view.press(
            &mut term,
            from_click,
            LEFT,
            3,
            NONE,
            None,
            &self::context(&forward, true, &nowhere),
        );
        assert_eq!(selected_text(&term, &options).as_deref(), Some("world"));
        view.press(
            &mut term,
            start,
            LEFT,
            1,
            Modifiers::CONTROL | Modifiers::ALT,
            None,
            &context,
        );
        assert_eq!(
            term.selection.as_ref().map(|selection| selection.ty),
            Some(SelectionType::Block)
        );
    }

    #[test]
    fn clicks_open_links_when_asked_to() {
        let mut term = term_with("go https://kde.org now");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let on_link = (Point::new(Line(0), Column(5)), Side::Left);
        let opened = vec![Effect::OpenLink("https://kde.org".into())];
        assert_eq!(
            view.press(&mut term, on_link, LEFT, 1, Modifiers::CONTROL, None, &context),
            opened
        );
        // A word that may name a file is looked up after the lock, as the front end does.
        let on_word = view.press(
            &mut term,
            (Point::new(Line(0), Column(0)), Side::Left),
            LEFT,
            1,
            Modifiers::CONTROL,
            None,
            &context,
        );
        assert!(matches!(on_word.as_slice(), [Effect::OpenLook(_)]), "{on_word:?}");
        assert!(resolved(on_word, &nowhere).is_empty());
        let by_click = Options {
            open_links_by_click: true,
            ..Options::default()
        };
        let click_context = self::context(&by_click, true, &nowhere);
        view.press(&mut term, on_link, LEFT, 1, NONE, None, &click_context);
        assert_eq!(
            view.release(&mut term, Some(on_link.0), LEFT, NONE, true, true, &click_context),
            opened
        );
        view.press(&mut term, on_link, LEFT, 1, NONE, None, &context);
        assert_ne!(
            view.release(&mut term, Some(on_link.0), LEFT, NONE, true, true, &context),
            opened
        );
    }

    #[test]
    fn the_middle_button_pastes() {
        let mut term = term_with("");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let cell = (Point::new(Line(0), Column(0)), Side::Left);
        let middle = Some(MouseButton::Middle);
        assert_eq!(
            view.press(&mut term, cell, middle, 1, NONE, Some(true), &context),
            [Effect::Paste { selection: true }]
        );
        assert!(view.press(&mut term, cell, middle, 1, NONE, None, &context).is_empty());
        assert!(
            view.press(&mut term, cell, Some(MouseButton::Right), 1, NONE, None, &context)
                .is_empty()
        );
    }

    #[test]
    fn programs_that_track_the_mouse_get_reports() {
        let mut term = term_with("\x1b[?1002h\x1b[?1006h");
        let mut view = View::default();
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let cell = (Point::new(Line(1), Column(2)), Side::Left);
        let next = (Point::new(Line(1), Column(3)), Side::Left);
        assert_eq!(
            view.press(&mut term, cell, LEFT, 1, NONE, None, &context),
            [Effect::Write(b"\x1b[<0;3;2M".to_vec())]
        );
        assert_eq!(
            view.motion(&mut term, next, NONE, &context),
            [Effect::Write(b"\x1b[<32;4;2M".to_vec())]
        );
        assert!(
            view.motion(&mut term, next, NONE, &context).is_empty(),
            "each cell once"
        );
        assert_eq!(
            view.release(&mut term, Some(next.0), LEFT, NONE, false, true, &context),
            [Effect::Write(b"\x1b[<0;4;2m".to_vec())]
        );
        assert_eq!(
            view.wheel(&term, Some(cell.0), WHEEL_NOTCH, true, &context),
            [Effect::Write(b"\x1b[<64;3;2M".to_vec())]
        );
        // Shift keeps the mouse for selecting, and so does a terminal that may not track it.
        assert_eq!(
            view.press(&mut term, cell, LEFT, 1, Modifiers::SHIFT, None, &context),
            [Effect::Repaint]
        );
        view.release(&mut term, Some(cell.0), LEFT, Modifiers::SHIFT, false, false, &context);
        let untracked = self::context(&options, false, &nowhere);
        assert_eq!(
            view.press(&mut term, cell, LEFT, 1, NONE, None, &untracked),
            [Effect::Repaint]
        );
        assert!(
            view.motion(&mut term, next, NONE, &context)
                .iter()
                .all(|effect| *effect == Effect::Repaint)
        );
    }

    #[test]
    fn the_wheel_scrolls_or_sends_arrows() {
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let mut view = View::default();
        let term = term_with("");
        assert_eq!(view.wheel(&term, None, 120.0, true, &context), [Effect::Scroll(3)]);
        assert_eq!(view.wheel(&term, None, -120.0, true, &context), [Effect::Scroll(-3)]);
        let full_screen = term_with("\x1b[?1049h\x1b[?1007h");
        assert_eq!(
            view.wheel(&full_screen, None, -120.0, true, &context),
            [Effect::Write(b"\x1bOB\x1bOB\x1bOB".to_vec())]
        );
        assert_eq!(
            view.wheel(&full_screen, None, 120.0, false, &context),
            [Effect::Scroll(3)]
        );
    }

    #[test]
    fn the_wheel_scrolls_by_how_far_it_turned() {
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let mut view = View::default();
        let term = term_with("");
        // A sideways wheel, or the start of a gesture on a touchpad.
        assert!(view.wheel(&term, None, 0.0, true, &context).is_empty());
        // A wheel with eight steps to a notch: three lines for the notch, not twenty-four.
        let lines: i32 = (0..8)
            .flat_map(|_| view.wheel(&term, None, 15.0, true, &context))
            .map(|effect| match effect {
                Effect::Scroll(lines) => lines,
                other => panic!("{other:?}"),
            })
            .sum();
        assert_eq!(lines, 3);
        // What is left of a turn does not count the other way.
        assert!(view.wheel(&term, None, 30.0, true, &context).is_empty());
        assert_eq!(view.wheel(&term, None, -40.0, true, &context), [Effect::Scroll(-1)]);
        // A touchpad moves pixels, a line for the height of a cell.
        assert_eq!(wheel_turn(0, 36, 18.0), 80.0);
        assert_eq!(wheel_turn(120, 0, 18.0), 120.0);
        assert_eq!(
            view.wheel(&term, None, wheel_turn(0, -36, 18.0), true, &context),
            [Effect::Scroll(-2)]
        );
    }

    #[test]
    fn a_wheel_turns_by_its_angle_and_a_touchpad_by_its_pixels() {
        assert_eq!(touch_pixels(120, 15, false), 0, "a notch of a wheel");
        assert_eq!(touch_pixels(-120, -15, false), 0);
        assert_eq!(touch_pixels(15, 2, false), 0, "a fine wheel");
        assert_eq!(touch_pixels(180, 15, true), 15, "a touchpad");
        assert_eq!(touch_pixels(19, 2, true), 2, "rounded");
        assert_eq!(touch_pixels(-180, -15, false), -15, "a pointing stick");
        assert_eq!(touch_pixels(120, 0, false), 0, "Windows");
        assert_eq!(touch_pixels(0, 15, false), 15);
        assert_eq!(touch_pixels(i32::MIN + 1, 1, false), 1);
        let turn = |angle, pixels, gesture| wheel_turn(angle, touch_pixels(angle, pixels, gesture), 18.0);
        assert_eq!(turn(120, 15, false), WHEEL_NOTCH);
        assert_eq!(turn(216, 18, true), WHEEL_NOTCH / NOTCH_LINES, "a line");
    }

    #[test]
    fn programs_get_the_wheel_once_for_each_notch() {
        let options = Options::default();
        let context = context(&options, true, &nowhere);
        let mut view = View::default();
        let term = tracking_term();
        let at = Some(Point::new(Line(0), Column(2)));
        let reports: Vec<Effect> = (0..8)
            .flat_map(|_| view.wheel(&term, at, -15.0, true, &context))
            .collect();
        assert_eq!(reports, [Effect::Write(b"\x1b[<65;3;1M".to_vec())]);
        assert!(view.wheel(&term, at, 0.0, true, &context).is_empty());
        // Zooming with Ctrl takes a step for each notch as well, and none for nothing.
        assert_eq!(view.wheel_zoom(0.0), 0);
        assert_eq!((0..7).map(|_| view.wheel_zoom(15.0)).sum::<i32>(), 0);
        assert_eq!(view.wheel_zoom(15.0), 1);
        assert_eq!(view.wheel_zoom(-240.0), -2);
    }

    #[test]
    fn an_empty_or_broken_pattern_leaves_no_old_matches() {
        let mut term = term_with("abc one abc\r\nabc");
        let mut view = View::default();
        assert!(view.find(&mut term, "abc", false, false, true, true));
        view.update_matches(&term);
        assert_eq!(view.matches().len(), 3);
        // A broken regular expression, as `foo(` while it is typed.
        assert!(!view.find(&mut term, "abc(", false, false, true, true));
        view.update_matches(&term);
        assert!(view.matches().is_empty());
        assert_eq!(view.search_lines(&term, 700), None);
        // The field emptied.
        assert!(view.find(&mut term, "abc", false, false, true, true));
        view.clear_search();
        view.update_matches(&term);
        assert!(view.matches().is_empty());
        assert_eq!(view.search_lines(&term, 700), None);
        assert!(term.selection.is_some(), "the selection of the last match stays");
    }

    #[test]
    fn the_marks_of_a_search_reach_the_end_of_a_long_history_once_a_row() {
        use std::fmt::Write as _;

        let mut term = term_with_history(20_000);
        let mut output = String::new();
        for line in 0..20_000 {
            let _ = write!(output, "x1 {line}\r\n");
        }
        output.push_str("the end");
        feed(&mut term, output.as_bytes());
        let mut view = View::default();
        // A match on every line: one mark for each of the 200 rows, the last at the bottom.
        assert!(view.find(&mut term, "x1", false, false, false, true));
        let lines = view.search_lines(&term, 200).unwrap();
        assert!(lines.len() <= 200 && lines.len() > 190, "{} marks", lines.len());
        assert!(lines.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(lines.first().is_some_and(|first| *first < 0.01), "{:?}", lines.first());
        assert!(lines.last().is_some_and(|last| *last > 0.99), "{:?}", lines.last());
        // A rare one has its marks where its matches are.
        assert!(view.find(&mut term, "the end|x1 10000 ", false, false, true, true));
        let rare = view.search_lines(&term, 200).unwrap();
        assert_eq!(rare.len(), 2, "{rare:?}");
        assert!((rare[0] - 0.5).abs() < 0.01 && rare[1] > 0.99, "{rare:?}");
    }

    #[test]
    fn a_match_that_wraps_past_the_bottom_of_the_view_ends_the_search() {
        // A wide character wrapped from a line that the view shows last into one it does not:
        // the search of the emulator went around the grid after it, again and again.
        let mut term = term_of(10, "a\r\nb\r\nc\r\nd\r\nabcdefghi日\r\n1\r\n2\r\n3\r\n4\r\n5");
        let wrapped = (term.topmost_line().0..=term.bottommost_line().0)
            .find(|&line| {
                term.grid()[Line(line)][Column(9)]
                    .flags
                    .contains(Flags::LEADING_WIDE_CHAR_SPACER)
            })
            .unwrap_or_default();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut view = View::default();
            let found = view.find(&mut term, "日", false, false, false, true);
            // The search scrolls to its match; the view goes back to where that line is last.
            term.scroll_display(Scroll::Bottom);
            term.scroll_display(Scroll::Delta(term.screen_lines() as i32 - 1 - wrapped));
            view.update_matches(&term);
            let backwards = view.find(&mut term, "日", true, false, false, true);
            let _ = sender.send((
                found,
                view.matches().len(),
                backwards,
                view.search_lines(&term, 700).map(|lines| lines.len()),
            ));
        });
        let done = receiver.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(done, Ok((true, 1, true, Some(1))));
    }

    #[test]
    fn copying_lines_that_start_with_half_a_wide_character_works() {
        // A line that starts with the second half of a wide character, which went into the
        // history before anything repaired it.
        let mut term = term_of(10, "a\r\n y\r\nb\x1b[3;1H");
        orphan(&mut term, 1);
        let text = |term: &Term<VoidListener>, start: Point, end: Point| text_between(term, start, end);
        let end = Point::new(Line(2), term.last_column());
        assert_eq!(text(&term, Point::new(Line(0), Column(0)), end), "a\n y\nb");
        assert_eq!(text(&term, Point::new(Line(1), Column(0)), end), " y\nb");
        assert_eq!(
            text(&term, Point::new(Line(1), Column(0)), Point::new(Line(1), Column(0))),
            ""
        );
        select_all(&mut term);
        // With the empty lines of the screen below.
        assert_eq!(
            selected_text(&term, &Options::default()).as_deref(),
            Some("a\n y\nb\n\n")
        );
        // A block from the first column, over the same lines.
        let mut block = Selection::new(SelectionType::Block, Point::new(Line(0), Column(0)), Side::Left);
        block.update(Point::new(Line(2), Column(1)), Side::Right);
        term.selection = Some(block);
        assert_eq!(selected_text(&term, &Options::default()).as_deref(), Some("a\n y\nb"));
    }

    #[test]
    fn copying_to_the_end_of_a_line_takes_the_wide_character_that_wrapped() {
        // The wide character does not fit in the last column and wraps into the next line.
        let copied = |output: &str, line: i32| {
            let mut term = term_of(10, output);
            let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(line), Column(0)), Side::Left);
            selection.update(Point::new(Line(line), Column(9)), Side::Right);
            term.selection = Some(selection);
            selected_text(&term, &Options::default())
        };
        assert_eq!(copied("x\r\naaaaaaaaa界", 1).as_deref(), Some("aaaaaaaaa界"));
        // In the top line of the alternate screen, which has no line before it.
        assert_eq!(copied("\x1b[?1049haaaaaaaaa界", 0).as_deref(), Some("aaaaaaaaa界"));
        // A line that ends on its own copies as before.
        assert_eq!(copied("x\r\naaaaaaaaab", 1).as_deref(), Some("aaaaaaaaab"));
    }

    #[test]
    fn a_wide_character_that_wrapped_and_went_ends_the_search() {
        // The character wrapped into the next line, which was erased after: the spacer at the end
        // of the line stays without it. The search used to skip the end of its range there.
        let mut term = term_of(10, "abcdefghi日\x1b[2K\x1b[2;1H");
        assert!(
            term.grid()[Line(0)][Column(9)]
                .flags
                .contains(Flags::LEADING_WIDE_CHAR_SPACER)
        );
        assert!(!term.grid()[Line(1)][Column(0)].flags.contains(Flags::WIDE_CHAR));
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut view = View::default();
            let found = (
                view.find(&mut term, "x", false, false, false, true),
                view.find(&mut term, "a", false, false, false, true),
            );
            let _ = sender.send(found);
        });
        assert_eq!(
            receiver.recv_timeout(std::time::Duration::from_secs(5)),
            Ok((false, true))
        );
    }

    #[test]
    fn a_search_ends_on_a_wide_character_that_it_steps_over() {
        // The wide character wrapped into the second line; the search stepped from the spacer
        // at the end of the first line over it, past an end on it, and went on around the grid.
        let term = term_of(10, "abcdefghi日\r\n\x1b[2;5H界");
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let point = |line, column| Point::new(Line(line), Column(column));
            let count = |pattern: &str, start: Point, end: Point| {
                let mut regex = RegexSearch::new(pattern).unwrap();
                matches_between(&term, &mut regex, start, end, 10).len()
            };
            let _ = sender.send([
                // Up to the wrapped character, up to the spacer before it, and on it alone.
                count("x", point(0, 0), point(1, 0)),
                count("日", point(0, 0), point(1, 0)),
                count("日", point(0, 0), point(0, 9)),
                count("日", point(1, 0), point(1, 0)),
                count("日", point(0, 9), point(0, 9)),
                // On a wide character of its own, alone.
                count("界", point(1, 4), point(1, 4)),
                count("[a-z]", point(0, 0), point(1, 0)),
            ]);
        });
        let found = receiver.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(found, Ok([0, 1, 1, 1, 1, 1, 9]));
    }

    #[test]
    fn a_pattern_that_matches_nothing_finds_nothing() {
        // As in the case the random test found: a search backwards for nothing went on forever.
        let mut term = term_of(10, "one two\r\n日本\r\nthree");
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut view = View::default();
            let mut found = Vec::new();
            for pattern in ["", "x*", "^", "$", "(?:)"] {
                found.push(view.find(&mut term, pattern, false, false, true, true));
                found.push(view.find(&mut term, pattern, true, false, true, true));
                view.update_matches(&term);
                found.push(!view.matches().is_empty() || view.search_lines(&term, 700).is_some());
            }
            // A pattern that matches something still does.
            found.push(view.find(&mut term, "t+", true, false, true, true));
            let _ = sender.send(found);
        });
        let found = receiver.recv_timeout(std::time::Duration::from_secs(5));
        let mut expected = vec![false; 15];
        expected.push(true);
        assert_eq!(found, Ok(expected));
    }

    #[test]
    fn the_search_selects_and_highlights() {
        let mut term = term_with("one two one\r\nthree one");
        let mut view = View::default();
        assert!(view.find(&mut term, "one", false, false, false, true));
        let first = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
            .unwrap();
        assert!(view.find(&mut term, "one", false, false, false, true));
        let second = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
            .unwrap();
        assert_ne!(first.start, second.start);
        assert!(view.find(&mut term, "ONE", true, false, false, true));
        assert!(!view.find(&mut term, "ONE", false, true, false, true));
        assert!(
            !view.find(&mut term, "(", false, false, true, true),
            "a broken pattern finds nothing"
        );
        assert!(view.find(&mut term, "t.o", false, false, true, true));
        view.update_matches(&term);
        assert_eq!(view.matches().len(), 1);
        assert_eq!(view.search_lines(&term, 700).map(|lines| lines.len()), Some(1));
        assert!(view.find(&mut term, "one", false, false, false, false));
        view.update_matches(&term);
        assert!(view.matches().is_empty() && view.search_lines(&term, 700).is_none());
        view.end_search(&mut term);
        assert!(term.selection.is_none());
    }

    #[test]
    fn links_are_found_under_the_pointer() {
        let directory = std::env::temp_dir().join(format!("kudari-view-links-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "").unwrap();
        let term = term_of(
            40,
            "(https://a.org/x) notes.txt \x1b]8;;https://kde.org\x1b\\KDE\x1b]8;;\x1b\\ \x1b]8;;file:///etc\x1b\\etc\x1b]8;;\x1b\\",
        );
        let options = Options::default();
        let found = || Some(directory.clone());
        let context = context(&options, true, &found);
        let at = |column: usize, files: bool| link_at(&term, Point::new(Line(0), Column(column)), files, &context);
        assert_eq!(
            at(3, true),
            Some(Link {
                target: "https://a.org/x".into(),
                start: Point::new(Line(0), Column(1)),
                cells: 15,
                hint: None,
            })
        );
        assert!(at(20, true).unwrap().target.ends_with("notes.txt"));
        assert_eq!(at(20, false), None);
        assert_eq!(at(17, true), None);
        let kde = at(29, true).unwrap();
        assert_eq!(
            (kde.target.as_str(), kde.start.column.0, kde.cells),
            ("https://kde.org", 28, 3)
        );
        // A local file through `file://` opens after the checks of a file in the text; on
        // Windows, /etc is no path of this computer.
        let etc = at(33, true).map(|link| link.target);
        assert_eq!(etc.as_deref(), cfg!(unix).then_some("/etc"));
        assert_eq!(at(33, false), None, "files only when asked for");
        let hidden = Options {
            escaped_links: false,
            ..Options::default()
        };
        let plain = link_at(
            &term,
            Point::new(Line(0), Column(29)),
            true,
            &self::context(&hidden, true, &found),
        );
        assert_eq!(plain, None);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// The address of the file is built from a path of Unix.
    #[test]
    #[cfg(unix)]
    fn a_hyperlink_of_another_kind_leaves_the_visible_text() {
        let directory = std::env::temp_dir().join(format!("kudari-hyperlinks-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("notes.txt"), "").unwrap();
        let notes = directory.join("notes.txt").to_string_lossy().into_owned();
        let host = crate::process::host();
        // As `ls --hyperlink=auto` writes it, with the name of this computer; a link of a scheme
        // that is not allowed around an address; one of another computer around a file name.
        let term = term_of(
            60,
            &format!(
                "\x1b]8;;file://{host}{notes}\x1b\\notes.txt\x1b]8;;\x1b\\ \x1b]8;;custom:x\x1b\\https://kde.org\x1b]8;;\x1b\\ \x1b]8;;file://elsewhere/x\x1b\\notes.txt\x1b]8;;\x1b\\"
            ),
        );
        let options = Options::default();
        let found = || Some(directory.clone());
        let context = context(&options, true, &found);
        let at =
            |column: usize| link_at(&term, Point::new(Line(0), Column(column)), true, &context).map(|link| link.target);
        let real = std::fs::canonicalize(&notes).unwrap().to_string_lossy().into_owned();
        assert_eq!(at(2).as_deref(), Some(real.as_str()));
        assert_eq!(at(14).as_deref(), Some("https://kde.org"));
        assert_eq!(at(28).as_deref(), Some(notes.as_str()));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn lines_and_everything_can_be_selected() {
        let mut term = term_with("first\r\nsecond");
        let options = Options::default();
        select_line(&mut term);
        assert_eq!(selected_text(&term, &options).as_deref(), Some("second\n"));
        select_all(&mut term);
        assert!(selected_text(&term, &options).unwrap().starts_with("first\nsecond"));
        assert_eq!(
            color_word_at(&term_with("x #ff0000"), Point::new(Line(0), Column(4))).as_deref(),
            Some("#ff0000")
        );
        assert_eq!(color_word_at(&term, Point::new(Line(0), Column(9))), None);
    }

    #[test]
    fn scrolling_stops_at_the_ends() {
        let mut term = term_with(&"x\r\n".repeat(20));
        assert_eq!(scroll(&mut term, 3), 3);
        assert_eq!(scroll(&mut term, 1000), 13);
        assert_eq!(scroll(&mut term, -1000), -16);
        assert_eq!(scroll_page(5, &Options::default()), 2);
        let full = Options {
            scroll_full_page: true,
            ..Options::default()
        };
        assert_eq!(scroll_page(5, &full), 5);
    }
}
