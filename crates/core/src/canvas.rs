// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Draws the paints of a frame with the fonts of a terminal, on whatever an interface draws on:
//! an image, or the graphics card, for which there is [`crate::quads`]. What an interface
//! draws on is a [`Canvas`]; [`Glyphs`] finds the glyphs of the texts and groups them.

use std::collections::HashMap;

use alacritty_terminal::vte::ansi::Rgb;

use crate::fonts::{Face, FontId, Fonts, Source};
use crate::render::{Paint, Rect};

/// What the paints of a frame are drawn on.
pub trait Canvas<S: Source> {
    /// Fills a rectangle, from 0 for an `alpha` that shows nothing to 255 for opaque.
    fn fill(&mut self, rect: &Rect, color: Rgb, alpha: u8);

    /// Draws glyphs of `font` in one color.
    fn glyphs(&mut self, fonts: &Fonts<S>, font: &S::Font, run: &Run);

    /// Draws a text that has no glyphs from `place` on, a point on its baseline; `behind` as in
    /// [`Run::behind`].
    fn text(&mut self, fonts: &Fonts<S>, face: Face, text: &str, place: (f64, f64), color: Rgb, behind: u32);
}

/// Glyphs of one font and color. They do not overlap, so their order does not matter.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub font: FontId,
    pub color: Rgb,
    pub glyphs: Vec<u32>,
    /// The point on the baseline of each glyph, in pixels of the interface.
    pub places: Vec<[f64; 2]>,
    /// What lies behind each glyph, as `0xffRRGGBB`, or 0 where that lets something through.
    pub behind: Vec<u32>,
}

/// The fonts of a terminal and the glyphs of a frame to draw with them, both kept from frame to
/// frame. Glyphs are grouped by font and color: most interfaces draw a group much faster than
/// each glyph on its own.
pub struct Glyphs<S: Source> {
    pub fonts: Fonts<S>,
    /// Leaves every text to the platform, as one without glyphs: a reference for tests.
    pub as_texts: bool,
    runs: Runs,
}

/// The groups of glyphs to draw.
#[derive(Default)]
struct Runs {
    /// The groups, of which the first `used` hold glyphs; the others keep their memory for the
    /// next ones.
    groups: Vec<Run>,
    used: usize,
    /// The index in `groups` by the number of the font and the color, as one number: a frame
    /// looks here for each glyph.
    by_key: HashMap<u64, usize>,
}

impl<S: Source> Glyphs<S> {
    pub fn new(fonts: Fonts<S>) -> Self {
        Self {
            fonts,
            as_texts: false,
            runs: Runs::default(),
        }
    }

    /// Draws `paints` on `canvas`, over the color `paper` of the background, or nothing where
    /// that lets the desktop through.
    pub fn draw(&mut self, paints: &[Paint], paper: Option<Rgb>, canvas: &mut impl Canvas<S>) {
        for paint in paints {
            match paint {
                Paint::Fill(rect, color) => {
                    // What comes before a fill stays under it.
                    self.runs.draw(&self.fonts, canvas);
                    canvas.fill(rect, *color, u8::MAX);
                }
                Paint::Shade(rect, color, alpha) => {
                    self.runs.draw(&self.fonts, canvas);
                    canvas.fill(rect, *color, *alpha);
                }
                Paint::Text {
                    x,
                    y,
                    text,
                    color,
                    font,
                    behind,
                } => {
                    let face = self.fonts.face(*font);
                    let behind = behind.or(paper).map_or(0, |behind| argb(behind, u8::MAX));
                    let (text, place) = (text.as_str(), (*x, *y));
                    if self.as_texts || !self.add(face, text, place, *color, behind) {
                        canvas.text(&self.fonts, face, text, place, *color, behind);
                    }
                }
            }
        }
        self.runs.draw(&self.fonts, canvas);
    }

    /// Adds the glyphs of `text`. False where it has none.
    fn add(&mut self, face: Face, text: &str, (x, y): (f64, f64), color: Rgb, behind: u32) -> bool {
        self.fonts.glyphs(face, text, |placed| {
            let (dx, dy) = placed.place;
            self.runs
                .push(placed.font, color, behind, placed.glyph, [x + dx, y + dy]);
        })
    }
}

impl Runs {
    /// More groups than this are not kept for the next frame: a program with many colors must
    /// not let them grow for good.
    const MOST: usize = 1024;

    /// Adds a glyph to the group of its font and color.
    fn push(&mut self, font: FontId, color: Rgb, behind: u32, glyph: u32, place: [f64; 2]) {
        let key = (font.number() << 32) | u64::from(argb(color, 0));
        let index = if let Some(&index) = self.by_key.get(&key) {
            index
        } else {
            let index = self.used;
            if let Some(run) = self.groups.get_mut(index) {
                run.font = font;
                run.color = color;
            } else {
                self.groups.push(Run {
                    font,
                    color,
                    glyphs: Vec::new(),
                    places: Vec::new(),
                    behind: Vec::new(),
                });
            }
            self.used += 1;
            self.by_key.insert(key, index);
            index
        };
        if let Some(run) = self.groups.get_mut(index) {
            run.glyphs.push(glyph);
            run.places.push(place);
            run.behind.push(behind);
        }
    }

    /// Draws the glyphs so far and empties the groups, in the order of their first glyph,
    /// which keeps the drawing the same from frame to frame.
    fn draw<S: Source>(&mut self, fonts: &Fonts<S>, canvas: &mut impl Canvas<S>) {
        for run in self.groups.iter_mut().take(self.used) {
            if let Some(font) = fonts.font(run.font) {
                canvas.glyphs(fonts, font, run);
            }
            run.glyphs.clear();
            run.places.clear();
            run.behind.clear();
        }
        self.used = 0;
        self.by_key.clear();
        self.groups.truncate(Self::MOST);
    }
}

/// A color as `0xAARRGGBB`.
fn argb(color: Rgb, alpha: u8) -> u32 {
    u32::from_be_bytes([alpha, color.r, color.g, color.b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::{Raster, Spot};
    use crate::fonts::Piece;
    use crate::render::{FontStyle, Glyph};

    /// Fonts that have each character as its number, but none for a control character.
    struct Numbers;

    impl Source for Numbers {
        type Font = ();

        fn font(&self, _: Face) -> Option<()> {
            Some(())
        }

        fn glyph(&self, (): &(), character: char) -> Option<u32> {
            (!character.is_control()).then_some(character.into())
        }

        /// Each character half a pixel to the right of the last; nothing for a control character.
        fn shape(&self, _: Face, text: &str) -> Vec<Piece<()>> {
            if text.contains(char::is_control) {
                return Vec::new();
            }
            let glyphs = text
                .chars()
                .enumerate()
                .map(|(at, character)| (character.into(), (at as f64 / 2.0, 1.0)))
                .collect();
            vec![Piece { font: (), glyphs }]
        }

        fn same(&self, (): &(), (): &()) -> bool {
            true
        }

        fn corrects(&self, (): &(), _: f64) -> bool {
            false
        }

        fn raster(&self, (): &(), _: u32, _: Spot) -> Raster {
            Raster::default()
        }

        fn raster_text(&self, _: Face, _: &str, _: Spot) -> Raster {
            Raster::default()
        }
    }

    /// Notes what is drawn on it.
    #[derive(Default)]
    struct Notes(Vec<String>);

    impl Canvas<Numbers> for Notes {
        fn fill(&mut self, rect: &Rect, color: Rgb, alpha: u8) {
            self.0.push(format!("fill {} {:x}", rect.x, argb(color, alpha)));
        }

        fn glyphs(&mut self, _: &Fonts<Numbers>, (): &(), run: &Run) {
            let glyphs: String = run.glyphs.iter().filter_map(|glyph| char::from_u32(*glyph)).collect();
            let places: Vec<f64> = run.places.iter().map(|[x, _]| *x).collect();
            let behind: Vec<String> = run.behind.iter().map(|behind| format!("{behind:x}")).collect();
            self.0.push(format!(
                "{glyphs} {:?} {:x} {places:?} {}",
                run.font,
                argb(run.color, 0),
                behind.join(",")
            ));
        }

        fn text(&mut self, _: &Fonts<Numbers>, face: Face, text: &str, place: (f64, f64), color: Rgb, behind: u32) {
            self.0.push(format!(
                "text {text:?} {face:?} {} {:x} {behind:x}",
                place.0,
                argb(color, 0)
            ));
        }
    }

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
    const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

    fn text(x: f64, text: &str, color: Rgb, bold: bool, behind: Option<Rgb>) -> Paint {
        Paint::Text {
            x,
            y: 10.0,
            text: Glyph::Text(text.to_owned()),
            color,
            font: FontStyle {
                bold,
                ..FontStyle::default()
            },
            behind,
        }
    }

    fn fill(x: f64) -> Rect {
        Rect {
            x,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }

    fn drawn(glyphs: &mut Glyphs<Numbers>, paints: &[Paint], paper: Option<Rgb>) -> Vec<String> {
        let mut notes = Notes::default();
        glyphs.draw(paints, paper, &mut notes);
        notes.0
    }

    #[test]
    fn glyphs_of_a_font_and_color_go_together_but_not_across_a_fill() {
        let mut glyphs = Glyphs::new(Fonts::new(Numbers));
        let paints = [
            text(0.0, "a", RED, false, None),
            text(1.0, "b", BLUE, false, None),
            text(2.0, "c", RED, false, Some(BLUE)),
            text(3.0, "d", RED, true, None),
            Paint::Fill(fill(4.0), BLUE),
            text(5.0, "e", RED, false, None),
            Paint::Shade(fill(6.0), RED, 128),
        ];
        let expected = [
            "ac Own(Regular) ff0000 [0.0, 2.0] ff000000,ff0000ff",
            "b Own(Regular) ff [1.0] ff000000",
            "d Own(Bold) ff0000 [3.0] ff000000",
            "fill 4 ff0000ff",
            "e Own(Regular) ff0000 [5.0] ff000000",
            "fill 6 80ff0000",
        ];
        let black = Some(Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(drawn(&mut glyphs, &paints, black), expected);
        // The groups kept for their memory bring nothing of the frame before.
        assert_eq!(drawn(&mut glyphs, &paints, black), expected);
        assert!(drawn(&mut glyphs, &[], black).is_empty());
        // Through a translucent background something else may show.
        assert_eq!(
            drawn(&mut glyphs, paints.get(..1).unwrap_or_default(), None),
            ["a Own(Regular) ff0000 [0.0] 0"]
        );
    }

    #[test]
    fn each_glyph_of_a_text_stands_at_its_place() {
        let mut glyphs = Glyphs::new(Fonts::new(Numbers));
        let drawn = drawn(&mut glyphs, &[text(3.0, "ab", RED, false, None)], None);
        assert_eq!(drawn, ["ab Own(Regular) ff0000 [3.0, 3.5] 0,0"]);
    }

    #[test]
    fn a_group_kept_for_its_memory_takes_the_next_font_and_color() {
        let mut glyphs = Glyphs::new(Fonts::new(Numbers));
        drawn(&mut glyphs, &[text(0.0, "a", RED, false, None)], None);
        let next = drawn(&mut glyphs, &[text(1.0, "b", BLUE, true, None)], None);
        assert_eq!(next, ["b Own(Bold) ff [1.0] 0"]);
    }

    #[test]
    fn a_text_without_glyphs_is_left_to_the_canvas() {
        let mut glyphs = Glyphs::new(Fonts::new(Numbers));
        let paints = [
            text(0.0, "\u{1}", RED, true, Some(BLUE)),
            text(1.0, "a", RED, false, None),
        ];
        let left = "text \"\\u{1}\" Bold 0 ff0000 ff0000ff";
        assert_eq!(
            drawn(&mut glyphs, &paints, None),
            [left, "a Own(Regular) ff0000 [1.0] 0"]
        );
        glyphs.as_texts = true;
        assert_eq!(
            drawn(&mut glyphs, &paints, None),
            [left, "text \"a\" Regular 1 ff0000 0"]
        );
    }
}
