// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The frames of a terminal for an interface that keeps them from one to the next: what a frame
//! shows goes from the terminal into a [`Sheet`], the lines that changed or all of them. That is
//! [`Quads`] for an interface that draws on the graphics card itself, which then only uploads
//! those, or a sheet of its own where the toolkit draws and keeps parts of a picture.

use std::ops::DerefMut;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Rgb;

use crate::badge::{Letters, Sign};
use crate::canvas::Glyphs;
use crate::colors::ColorScheme;
use crate::fonts::{Face, FontId, Source};
use crate::frames::{Changes, Frames, Look};
use crate::options::Options;
use crate::pane::Pane;
use crate::quads::Quads;
use crate::render::{self, LinePaints, Paint, Rect};
use crate::view::HintWord;

/// What an interface keeps the frame of a terminal in, the parts of each line apart.
///
/// Each frame begins with [`Self::begin`]. A whole one goes on with [`Self::whole`],
/// [`Self::background`] and [`Self::badge`]; one of lines that changed comes only where
/// [`Self::keeps`] tells that the last one is still there. Both end with [`Self::lines`] and
/// [`Self::finish`].
pub trait Sheet<S: Source + Letters>: Default {
    /// Begins a frame with `ratio` pixels of the device for each of the interface, whose textures
    /// have sides of at most `most`.
    fn begin(&mut self, ratio: f64, most: u32);

    /// Whether lines that changed are enough for the frame begun.
    fn keeps(&self) -> bool;

    /// Makes the frame a whole one, with nothing on it yet.
    fn whole(&mut self);

    /// Fills `rect` under all lines of a whole frame.
    fn background(&mut self, rect: &Rect, color: Rgb);

    /// Gives a whole frame a badge, which lies over the background.
    fn badge(&mut self, letters: &S, sign: &Sign);

    /// Takes each of `lines` anew from its `paints`, as [`render::lines_apart`] gives them, over
    /// the color `paper` of the background, or nothing where that lets the desktop through.
    fn lines(&mut self, glyphs: &mut Glyphs<S>, paints: &[Paint], lines: &[LinePaints], paper: Option<Rgb>);

    /// Whether the frame can be shown. Where one of lines that changed cannot, a whole one follows.
    fn finish(&mut self) -> bool;

    /// Forgets the frame: the next one is whole.
    fn clear(&mut self);
}

/// What a frame shows besides its terminal.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub look: Look,
    pub options: &'a Options,
    pub scheme: &'a ColorScheme,
    /// The text of the badge, read before the terminal was locked, as that looks at processes.
    pub badge: Option<&'a str>,
    /// The cursor is in the phase of a blink where it does not show.
    pub cursor_hidden: bool,
    /// How far the cursor shows, from 0 to 1, while it fades in and out.
    pub cursor_fade: f64,
    /// Whether the numbers of the links show.
    pub hints: bool,
    /// Fills the background, or leaves it to what lies behind the terminal.
    pub opaque: bool,
    /// The largest side of a texture of the device.
    pub most: u32,
}

impl Shown<'_> {
    fn paper(&self) -> Option<Rgb> {
        self.opaque.then_some(self.scheme.background)
    }
}

/// What the lines of the last frame were drawn with, apart from the terminal.
struct Drawn {
    look: Look,
    fonts: u64,
    opaque: bool,
    badge: bool,
    options: Options,
    scheme: ColorScheme,
}

impl Drawn {
    /// Whether this is what `shown` is drawn with. Asked for each frame, so it copies nothing.
    fn fits(&self, shown: &Shown, fonts: u64) -> bool {
        self.look == shown.look
            && self.fonts == fonts
            && self.opaque == shown.opaque
            && self.badge == shown.badge.is_some()
            && self.options == *shown.options
            && self.scheme == *shown.scheme
    }
}

/// What a frame did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Whether the frame can be shown. Where it cannot, as its glyphs are more than the device
    /// has room for, nothing of it is there, and the interface drops its buffers of the last one.
    pub ready: bool,
    /// Whether all of it was drawn, and not only lines that changed.
    pub whole: bool,
    /// The words on the screen to look for files among, for the numbers of the links; see
    /// [`Pane::look_for_hint_files`].
    pub words: Option<Vec<HintWord>>,
}

/// The frames of one terminal.
#[derive(Default)]
pub struct Screen<P = Quads> {
    frames: Frames,
    sheet: P,
    last: Option<Drawn>,
    /// What the interface had of the last frame is gone, and the sheet does not know yet.
    gone: bool,
    /// What the frame paints, kept for its memory.
    paints: Vec<Paint>,
    parts: Vec<LinePaints>,
}

impl<P> Screen<P> {
    /// Draws a frame of the terminal that `lock` locks. Only reading it holds the lock, so that
    /// its program goes on while the glyphs are drawn.
    pub fn draw<S, T, L>(
        &mut self,
        mut lock: impl FnMut() -> L,
        pane: &mut Pane,
        glyphs: &mut Glyphs<S>,
        shown: &Shown,
    ) -> Outcome
    where
        P: Sheet<S>,
        S: Source + Letters,
        T: EventListener,
        L: DerefMut<Target = Term<T>>,
    {
        let fonts = glyphs.fonts.key(FontId::Own(Face::Regular));
        let same = self.last.as_ref().is_some_and(|last| last.fits(shown, fonts));
        if !same {
            self.last = Some(Drawn {
                look: shown.look,
                fonts,
                opaque: shown.opaque,
                badge: shown.badge.is_some(),
                options: shown.options.clone(),
                scheme: shown.scheme.clone(),
            });
        }
        if std::mem::take(&mut self.gone) {
            self.sheet.clear();
        }
        self.sheet.begin(shown.look.place.pixel_ratio, shown.most);
        let keeps = same && self.sheet.keeps();
        let mut words = None;
        let mut changed = {
            let mut term = lock();
            // Always asked, as the emulator counts its changes from here on.
            let changes = self.frames.changes(&mut term, pane.view(), shown.hints, shown.badge);
            let lines = match changes {
                // The line of the cursor is always among them, which lets it blink.
                Changes::Lines(lines) if keeps => Some(lines),
                _ => None,
            };
            self.read(&mut term, pane, shown, lines.as_deref(), &mut words);
            lines.is_some()
        };
        if changed && !self.build(glyphs, shown, false) {
            // The atlas started again, or the screen has other lines by now.
            self.sheet.begin(shown.look.place.pixel_ratio, shown.most);
            self.read(&mut lock(), pane, shown, None, &mut words);
            changed = false;
        }
        let ready = changed || self.build(glyphs, shown, true);
        if !ready {
            self.forget();
        }
        Outcome {
            ready,
            whole: !changed,
            words,
        }
    }

    /// The frame, to show.
    pub fn sheet(&mut self) -> &mut P {
        &mut self.sheet
    }

    /// The buffers of the interface are gone, as with its device: the next frame is whole, and
    /// all of its glyphs have to go to the new one, as [`crate::atlas::Atlas::all`] tells them.
    pub fn forget(&mut self) {
        self.last = None;
        self.gone = true;
    }

    /// Takes the paints of `lines` from the terminal, or of all.
    fn read<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        pane: &mut Pane,
        shown: &Shown,
        lines: Option<&[i32]>,
        words: &mut Option<Vec<HintWord>>,
    ) {
        let all: Vec<i32>;
        let lines = if let Some(lines) = lines {
            lines
        } else {
            *words = pane.hints(term, shown.hints);
            // Output that came since the last search would else show the matches before it.
            pane.view_mut().update_matches(term);
            self.frames.whole(term, pane.view(), shown.hints, shown.badge);
            all = (0..term.screen_lines() as i32).collect();
            &all
        };
        let mut scene = shown.look.scene(term, shown.scheme, pane.view());
        scene.cursor_apart = false;
        scene.cursor_hidden = shown.cursor_hidden;
        scene.cursor_fade = shown.cursor_fade;
        self.parts = render::lines_apart(term, shown.options, &scene, lines.iter().copied(), &mut self.paints);
    }

    /// Builds the geometry of what was read. False where that cannot be shown.
    fn build<S>(&mut self, glyphs: &mut Glyphs<S>, shown: &Shown, whole: bool) -> bool
    where
        P: Sheet<S>,
        S: Source + Letters,
    {
        if whole {
            self.sheet.whole();
            let place = shown.look.place;
            if let Some(paper) = shown.paper() {
                let all = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: place.width,
                    height: place.height,
                };
                self.sheet.background(&all, paper);
            }
            let badge = shown.options.badge.as_ref().zip(shown.badge);
            let sign = badge.and_then(|(badge, text)| {
                let font = glyphs.fonts.key(FontId::Own(Face::Regular));
                Sign::new(glyphs.fonts.source(), font, badge, text, place.width, place.cell_height)
            });
            if let Some(sign) = sign {
                self.sheet.badge(glyphs.fonts.source(), &sign);
            }
        }
        self.sheet.lines(glyphs, &self.paints, &self.parts, shown.paper());
        self.sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;
    use crate::badge::tests::badge;
    use crate::colors;
    use crate::fonts::Fonts;
    use crate::pane::Geometry;
    use crate::quads::tests::{Card, Seen, Tiles};

    /// A terminal with its frames and what an interface has of them on the graphics card.
    struct Window {
        term: RefCell<Term<VoidListener>>,
        processor: Processor<StdSyncHandler>,
        pane: Pane,
        glyphs: Glyphs<Tiles>,
        screen: Screen,
        card: Card,
        options: Options,
        look: Look,
        scheme: ColorScheme,
        badge: Option<&'static str>,
        cursor_hidden: bool,
        opaque: bool,
    }

    const MOST: u32 = 4096;

    impl Window {
        fn new() -> Self {
            let place = Geometry {
                width: 200.0,
                height: 120.0,
                cell_width: 10.0,
                cell_height: 20.0,
                pixel_ratio: 1.0,
            };
            let mut window = Self {
                term: RefCell::new(Term::new(Config::default(), &TermSize::new(20, 6), VoidListener)),
                processor: Processor::new(),
                pane: Pane::default(),
                glyphs: Glyphs::new(Fonts::new(Tiles)),
                screen: Screen::default(),
                card: Card::default(),
                options: Options::default(),
                look: Look {
                    place,
                    ascent: 15.0,
                    bold_intense: false,
                    focused: true,
                },
                scheme: ColorScheme::clone(&colors::active()),
                badge: None,
                cursor_hidden: false,
                opaque: true,
            };
            window.print("first\r\nsecond\r\nthird");
            assert!(window.frame(), "the first frame is whole");
            window
        }

        fn print(&mut self, output: &str) {
            self.processor.advance(self.term.get_mut(), output.as_bytes());
        }

        fn outcome(&mut self, screen: Option<&mut Screen>, most: u32) -> Outcome {
            let shown = Shown {
                look: self.look,
                options: &self.options,
                scheme: &self.scheme,
                badge: self.badge,
                cursor_hidden: self.cursor_hidden,
                cursor_fade: 1.0,
                hints: false,
                opaque: self.opaque,
                most,
            };
            let screen = screen.unwrap_or(&mut self.screen);
            screen.draw(|| self.term.borrow_mut(), &mut self.pane, &mut self.glyphs, &shown)
        }

        /// Draws a frame, and checks that it shows what one drawn from nothing does. Tells whether
        /// it was a whole one.
        fn frame(&mut self) -> bool {
            let outcome = self.outcome(None, MOST);
            assert!(outcome.ready);
            self.card.take(self.screen.sheet());
            let (mut fresh, mut card) = (Screen::default(), Card::default());
            let reference = self.outcome(Some(&mut fresh), MOST);
            assert!(reference.ready && reference.whole);
            card.take(fresh.sheet());
            let seen = |card: &Card, screen: &mut Screen| -> Vec<Seen> { card.seen(screen.sheet().atlas()) };
            let (kept, anew) = (seen(&self.card, &mut self.screen), seen(&card, &mut fresh));
            let differs = kept.iter().zip(&anew).position(|(one, other)| one != other);
            let part = |all: &[Seen]| {
                differs.and_then(|at| {
                    all.get(at)
                        .map(|(place, color, kind, _)| (place.map(f32::from_bits), *color, *kind))
                })
            };
            assert!(
                kept == anew,
                "{} and {} parts; at {differs:?} {:?} and {:?}",
                kept.len(),
                anew.len(),
                part(&kept),
                part(&anew)
            );
            outcome.whole
        }

        fn seen(&mut self) -> Vec<Seen> {
            self.card.seen(self.screen.sheet().atlas())
        }
    }

    #[test]
    fn output_draws_only_its_lines() {
        let mut window = Window::new();
        window.print(" more");
        assert!(!window.frame());
        window.print("\x1b[2;1Hchanged\x1b[K");
        assert!(!window.frame());
        // The cursor leaves nothing where it was.
        window.print("\x1b[6;10H");
        assert!(!window.frame());
        // Nothing new is no reason for a whole frame either.
        assert!(!window.frame());
    }

    #[test]
    fn the_cursor_blinks_without_a_whole_frame() {
        let mut window = Window::new();
        window.print("\x1b[2;3H");
        window.frame();
        let shown = window.seen();
        window.cursor_hidden = true;
        assert!(!window.frame());
        assert_ne!(window.seen(), shown, "it goes");
        window.cursor_hidden = false;
        assert!(!window.frame());
        assert_eq!(window.seen(), shown, "it comes back");
    }

    #[test]
    fn another_look_draws_everything_again() {
        type Change = (&'static str, fn(&mut Window));
        let changes: [Change; 7] = [
            ("the focus", |window| window.look.focused = false),
            ("the size", |window| window.look.place.width = 240.0),
            ("the background", |window| window.opaque = false),
            ("the colors", |window| window.scheme.foreground.r ^= 1),
            ("the options", |window| {
                window.options.cursor_color = Some(Rgb { r: 1, g: 2, b: 3 });
            }),
            ("the fonts", |window| window.glyphs = Glyphs::new(Fonts::new(Tiles))),
            ("the scale", |window| window.look.place.pixel_ratio = 2.0),
        ];
        for (what, change) in changes {
            let mut window = Window::new();
            window.print("x");
            assert!(!window.frame());
            change(&mut window);
            assert!(window.frame(), "{what}");
            window.print("x");
            assert!(!window.frame(), "after {what}");
        }
    }

    #[test]
    fn a_selection_comes_and_goes() {
        let mut window = Window::new();
        let at = |line, column| Point::new(Line(line), Column(column));
        let mut selection = Selection::new(SelectionType::Simple, at(0, 1), Side::Left);
        selection.update(at(1, 3), Side::Right);
        window.term.get_mut().selection = Some(selection);
        assert!(window.frame());
        window.term.get_mut().selection = None;
        assert!(window.frame());
        window.print("x");
        assert!(!window.frame());
    }

    #[test]
    fn the_badge_stays_under_the_lines_that_change() {
        let mut window = Window::new();
        window.options.badge = Some(badge());
        window.badge = Some("name");
        assert!(window.frame());
        assert!(!window.screen.sheet().badge_area().is_empty());
        window.print("x");
        assert!(!window.frame());
        assert!(!window.screen.sheet().badge_area().is_empty());
        window.badge = None;
        assert!(window.frame());
        assert!(window.screen.sheet().badge_area().is_empty());
    }

    #[test]
    fn another_size_of_the_screen_is_a_whole_frame() {
        let mut window = Window::new();
        window.term.get_mut().resize(TermSize::new(20, 9));
        assert!(window.frame());
        window.term.get_mut().resize(TermSize::new(20, 3));
        assert!(window.frame());
    }

    #[test]
    fn a_search_marks_what_came_after_it_as_well() {
        let mut window = Window::new();
        let found = window
            .pane
            .view_mut()
            .find(window.term.get_mut(), "second", false, false, false, true);
        assert!(found);
        assert!(window.frame());
        window.print("\r\nsecond");
        assert!(window.frame());
        assert_eq!(window.pane.view().matches().len(), 2);
    }

    #[test]
    fn only_an_opaque_frame_has_a_background() {
        let mut window = Window::new();
        let whole = |window: &mut Window| {
            let place = window.look.place;
            let all = [0.0, 0.0, place.width as f32, place.height as f32].map(f32::to_bits);
            window.seen().iter().any(|(place, ..)| *place == all)
        };
        assert!(whole(&mut window));
        window.opaque = false;
        assert!(window.frame());
        assert!(!whole(&mut window), "what lies behind shows through");
    }

    #[test]
    fn a_new_device_gets_everything() {
        let mut window = Window::new();
        window.screen.forget();
        window.card = Card::default();
        assert!(window.frame());
        window.print("x");
        assert!(!window.frame());
    }

    #[test]
    fn a_frame_that_does_not_fit_is_not_shown_and_the_next_one_is_whole() {
        let mut window = Window::new();
        window.term.get_mut().resize(TermSize::new(100, 40));
        assert!(window.frame());
        // More glyphs than a small texture takes: each character in four fonts.
        let characters: String = ('\u{100}'..'\u{2af}').chain('\u{400}'..'\u{480}').collect();
        for font in ["0", "0;1", "0;3", "0;1;3"] {
            window.print(&format!("\x1b[{font}m{characters}"));
        }
        let outcome = window.outcome(None, 512);
        assert!(!outcome.ready && outcome.whole);
        window.card = Card::default();
        assert!(window.frame());
        window.print("\r\x1b[K");
        assert!(!window.frame());
    }
}
