// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What a frame of a terminal draws again: the lines that changed or all of it, and whether the
//! image of the cursor stays. An interface asks before each frame and draws what it gets, so
//! that a typed key costs a line and not a screen.

use std::ops::Range;

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::TermDamage;

use crate::colors::ColorScheme;
use crate::options::Options;
use crate::pane;
use crate::render::{self, Paint, Rect, Scene};
use crate::view::{self, View};

/// Where a terminal lies in the interface and how it shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub place: pane::Geometry,
    /// From the top of a cell to the baseline of its text, in whole pixels of the device.
    pub ascent: f64,
    /// Bold text in the intense colors.
    pub bold_intense: bool,
    pub focused: bool,
}

impl Look {
    /// What the paints of a frame of `term` are made from. The cursor is drawn apart, by
    /// [`Frames::cursor`].
    pub fn scene<'a, T>(&self, term: &Term<T>, scheme: &'a ColorScheme, view: &'a View) -> Scene<'a> {
        Scene {
            hints: view.hints(),
            matches: view.matches(),
            ..self.plain_scene(term, scheme)
        }
    }

    fn plain_scene<'a, T>(&self, term: &Term<T>, scheme: &'a ColorScheme) -> Scene<'a> {
        let (origin_x, origin_y) = self.place.origin(term.columns(), term.screen_lines());
        Scene {
            geometry: render::Geometry {
                origin_x,
                origin_y,
                cell_width: self.place.cell_width,
                cell_height: self.place.cell_height,
                ascent: self.ascent,
                pixel_ratio: self.place.pixel_ratio,
            },
            scheme,
            bold_intense: self.bold_intense,
            focused: self.focused,
            cursor_hidden: false,
            cursor_fade: 1.0,
            cursor_apart: true,
            hints: &[],
            matches: &[],
        }
    }
}

/// What a frame has to draw again since the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changes {
    /// These lines of the screen, from the top, each once. The emulator always tells the one of
    /// the cursor.
    Lines(Vec<i32>),
    /// The whole frame, which the interface tells [`Frames::whole`].
    All,
}

/// The cursor of a frame, which an interface draws into an image of its own over the frame:
/// blinking and fading then only change how much of it shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Cursor {
    /// None shows.
    Hidden,
    /// It looks as in the last frame, at these cells, so that its image stays.
    Kept(Rect),
    /// These paints draw it, from the corner of its cells on, which are the rectangle.
    Drawn(Rect, Vec<Paint>),
}

/// What the last frame of a terminal showed, as far as the next one depends on it.
#[derive(Debug, Default)]
pub struct Frames {
    /// It showed only what the emulator tells changes of.
    plain: bool,
    /// The text of the badge it showed, if any.
    badge: Option<String>,
    /// What the image of the cursor shows, and the fonts it was drawn with, by `fonts`.
    cursor: Option<(Rect, Vec<Paint>, u32)>,
    /// Counts the changes of the fonts, which change the look of the same paints.
    fonts: u32,
}

impl Frames {
    /// What changed in `term` since the last call, which the emulator then forgets. All of the
    /// frame, where the emulator tells so, or where this or the last frame shows what it does
    /// not tell changes of: a selection, the matches of a search, link numbers (`hints`), a new
    /// text of the `badge`, or the history.
    pub fn changes<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        view: &View,
        hints: bool,
        badge: Option<&str>,
    ) -> Changes {
        let changed = match term.damage() {
            TermDamage::Full => None,
            TermDamage::Partial(lines) => Some(lines.map(|line| line.line as i32).collect::<Vec<_>>()),
        };
        term.reset_damage();
        let plain = self.is_plain(term, view, hints, badge);
        let was_plain = std::mem::replace(&mut self.plain, plain);
        changed
            .filter(|_| plain && was_plain)
            .map_or(Changes::All, Changes::Lines)
    }

    /// Notes what a whole frame of `term` shows, once `view` has its link numbers and matches.
    pub fn whole<T>(&mut self, term: &Term<T>, view: &View, hints: bool, badge: Option<&str>) {
        self.badge = badge.map(str::to_owned);
        self.plain = self.is_plain(term, view, hints, badge);
    }

    /// Whether a frame shows only what the emulator tells changes of.
    fn is_plain<T>(&self, term: &Term<T>, view: &View, hints: bool, badge: Option<&str>) -> bool {
        term.selection.is_none()
            && term.grid().display_offset() == 0
            && !view::selection_mode(term)
            && !view.highlighting()
            && view.matches().is_empty()
            && view.hints().is_empty()
            && !hints
            && badge.is_none_or(|text| self.badge.as_deref() == Some(text))
    }

    /// The fonts or the scale changed: the image of the cursor has to be drawn again.
    pub fn fonts_changed(&mut self) {
        self.fonts = self.fonts.wrapping_add(1);
    }

    /// The cursor of `term` as a frame shows it. An interface that no longer has the image of
    /// the last one, as after a new size of the cells, gets it `Drawn` without `may_keep`.
    pub fn cursor<T: EventListener>(
        &mut self,
        term: &Term<T>,
        options: &Options,
        scheme: &ColorScheme,
        look: &Look,
        may_keep: bool,
    ) -> Cursor {
        let mut paints = Vec::new();
        let Some(cells) = render::cursor_into(term, options, &look.plain_scene(term, scheme), &mut paints) else {
            self.cursor = None;
            return Cursor::Hidden;
        };
        let paints = paints
            .into_iter()
            .map(|paint| paint.moved(-cells.x, -cells.y))
            .collect();
        let drawn = (cells, paints, self.fonts);
        if may_keep && self.cursor.as_ref() == Some(&drawn) {
            return Cursor::Kept(cells);
        }
        let (_, paints, _) = self.cursor.insert(drawn);
        Cursor::Drawn(cells, paints.clone())
    }
}

/// Lines of the screen that an interface draws again into the image of the last frame, which it
/// clears there first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Band {
    pub lines: Range<i32>,
    /// The lines to draw for it, cut to `lines`: with those just outside, whose glyphs can
    /// reach into it.
    pub drawn: Range<i32>,
}

/// The bands for the lines that `changed`, from the top, on a screen of `screen` lines: each
/// line with one on each side, for glyphs and lines that reach over, joined where they touch.
#[must_use]
pub fn bands(changed: &[i32], screen: i32) -> Vec<Band> {
    let mut bands: Vec<Band> = Vec::new();
    for line in changed {
        let lines = (line - 1).max(0)..(line + 2).min(screen);
        match bands.last_mut() {
            Some(last) if lines.start <= last.lines.end => last.lines.end = last.lines.end.max(lines.end),
            _ => bands.push(Band {
                drawn: lines.clone(),
                lines,
            }),
        }
    }
    for band in &mut bands {
        band.drawn = (band.lines.start - 1).max(0)..(band.lines.end + 1).min(screen);
    }
    bands
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    struct Shown {
        term: Term<VoidListener>,
        processor: Processor<StdSyncHandler>,
        view: View,
        frames: Frames,
        hints: bool,
        badge: Option<&'static str>,
    }

    impl Shown {
        /// A terminal of 20 columns and 6 lines whose frames so far are drawn.
        fn new() -> Self {
            let mut shown = Self {
                term: Term::new(Config::default(), &TermSize::new(20, 6), VoidListener),
                processor: Processor::new(),
                view: View::default(),
                frames: Frames::default(),
                hints: false,
                badge: None,
            };
            shown.print("first\r\nsecond\r\n");
            assert_eq!(shown.frame(), Changes::All, "the first frame");
            shown
        }

        fn print(&mut self, output: &str) {
            self.processor.advance(&mut self.term, output.as_bytes());
        }

        /// Draws a frame as an interface does, and gives what it drew.
        fn frame(&mut self) -> Changes {
            let changes = self.frames.changes(&mut self.term, &self.view, self.hints, self.badge);
            if changes == Changes::All {
                self.view.update_matches(&self.term);
                self.frames.whole(&self.term, &self.view, self.hints, self.badge);
            }
            changes
        }

        /// The frames once `change` is made, while it lasts, and after `undo`.
        fn around(&mut self, what: &str, change: impl Fn(&mut Self), undo: impl Fn(&mut Self)) {
            change(self);
            assert_eq!(self.frame(), Changes::All, "{what} comes");
            self.print("x");
            assert_eq!(self.frame(), Changes::All, "{what} shows");
            undo(self);
            assert_eq!(self.frame(), Changes::All, "{what} goes");
            self.print("x");
            assert_eq!(self.frame(), Changes::Lines(vec![2]), "after {what}");
        }

        fn cursor(&mut self, look: &Look, may_keep: bool) -> Cursor {
            let scheme = ColorScheme::default();
            self.frames
                .cursor(&self.term, &Options::default(), &scheme, look, may_keep)
        }
    }

    const LOOK: Look = Look {
        place: pane::Geometry {
            width: 200.0,
            height: 120.0,
            cell_width: 10.0,
            cell_height: 20.0,
            pixel_ratio: 1.0,
        },
        ascent: 15.0,
        bold_intense: true,
        focused: true,
    };

    #[test]
    fn a_frame_draws_only_the_lines_that_changed() {
        let mut shown = Shown::new();
        assert_eq!(shown.frame(), Changes::Lines(vec![2]), "the line of the cursor");
        shown.print("\x1b7\x1b[4;1Hx\x1b8");
        assert_eq!(shown.frame(), Changes::Lines(vec![2, 3]));
        // From the bottom up, and one of them twice.
        shown.print("\x1b[5;1Ha\x1b[1;1Hb\x1b[5;3Hc");
        assert_eq!(shown.frame(), Changes::Lines(vec![0, 2, 4]));
        assert_eq!(shown.frame(), Changes::Lines(vec![4]));
        shown.term.resize(TermSize::new(30, 6));
        assert_eq!(shown.frame(), Changes::All);
    }

    #[test]
    fn what_the_emulator_does_not_tell_draws_whole_frames_until_it_is_gone() {
        let mut shown = Shown::new();
        shown.around(
            "a selection",
            |shown| view::select_all(&mut shown.term),
            |shown| shown.term.selection = None,
        );
        shown.around(
            "the selection mode",
            |shown| {
                view::toggle_selection_mode(&mut shown.term);
            },
            |shown| {
                view::toggle_selection_mode(&mut shown.term);
            },
        );
        shown.around(
            "a search",
            |shown| {
                shown.view.find(&mut shown.term, "first", true, false, false, true);
                shown.term.selection = None;
            },
            |shown| shown.view.clear_search(),
        );
        shown.around("link numbers", |shown| shown.hints = true, |shown| shown.hints = false);
    }

    #[test]
    fn the_history_draws_whole_frames() {
        let mut shown = Shown::new();
        shown.print("\r\n\n\n\n\n\n");
        assert_eq!(shown.frame(), Changes::All, "it scrolls");
        shown.term.scroll_display(Scroll::Delta(2));
        assert_eq!(shown.frame(), Changes::All, "scrolled back");
        shown.print("x");
        assert_eq!(shown.frame(), Changes::All, "output below the view");
        shown.term.scroll_display(Scroll::Bottom);
        assert_eq!(shown.frame(), Changes::All, "back at the end");
        shown.print("x");
        assert_eq!(shown.frame(), Changes::Lines(vec![5]));
    }

    #[test]
    fn only_a_new_text_of_the_badge_draws_a_whole_frame() {
        let mut shown = Shown::new();
        for badge in [Some("one"), Some("two")] {
            shown.badge = badge;
            assert_eq!(shown.frame(), Changes::All, "{badge:?}");
            shown.print("x");
            assert_eq!(shown.frame(), Changes::Lines(vec![2]), "{badge:?} stays");
        }
    }

    #[test]
    fn the_scene_has_the_matches_and_the_link_numbers_of_the_view() {
        let mut shown = Shown::new();
        shown.view.find(&mut shown.term, "s", true, false, false, true);
        shown.view.update_matches(&shown.term);
        shown.view.set_hints(vec![("https://a.org".to_string(), 1, 2)]);
        let scheme = ColorScheme::default();
        let scene = LOOK.scene(&shown.term, &scheme, &shown.view);
        assert_eq!(scene.matches.len(), 2, "in first and second");
        assert_eq!(scene.hints, shown.view.hints());
    }

    #[test]
    fn the_cursor_keeps_its_image_while_it_looks_the_same() {
        let mut shown = Shown::new();
        let Cursor::Drawn(cells, paints) = shown.cursor(&LOOK, true) else {
            panic!("the first one is drawn");
        };
        let (x, y) = LOOK.place.origin(20, 6);
        assert_eq!((cells.x, cells.y, cells.width, cells.height), (x, y + 40.0, 10.0, 20.0));
        // From the corner of its cells.
        assert!(
            matches!(paints.first(), Some(Paint::Fill(rect, _)) if rect.x < 10.0 && rect.y < 20.0),
            "{paints:?}"
        );
        assert_eq!(shown.cursor(&LOOK, true), Cursor::Kept(cells));
        assert!(matches!(shown.cursor(&LOOK, false), Cursor::Drawn(..)), "no image left");
        shown.frames.fonts_changed();
        assert!(matches!(shown.cursor(&LOOK, true), Cursor::Drawn(..)), "other fonts");
        assert_eq!(shown.cursor(&LOOK, true), Cursor::Kept(cells));
        let unfocused = Look { focused: false, ..LOOK };
        assert!(
            matches!(shown.cursor(&unfocused, true), Cursor::Drawn(..)),
            "a hollow one"
        );
        shown.print("x");
        assert!(matches!(shown.cursor(&unfocused, true), Cursor::Drawn(..)), "it moved");
        shown.print("\x1b[?25l");
        assert_eq!(shown.cursor(&unfocused, true), Cursor::Hidden);
        shown.print("\x1b[?25h");
        assert!(
            matches!(shown.cursor(&unfocused, true), Cursor::Drawn(..)),
            "it shows again"
        );
    }

    #[test]
    fn changed_lines_draw_with_a_line_on_each_side_joined_where_they_touch() {
        let band = |lines: Range<i32>, drawn: Range<i32>| Band { lines, drawn };
        assert_eq!(bands(&[5], 24), vec![band(4..7, 3..8)]);
        // Lines two apart touch with their neighbours; the edges of the screen stay inside.
        assert_eq!(
            bands(&[0, 7, 9, 23], 24),
            vec![band(0..2, 0..3), band(6..11, 5..12), band(22..24, 21..24)]
        );
        assert_eq!(bands(&[], 24), vec![]);
    }
}
