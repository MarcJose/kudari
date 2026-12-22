// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The frames of the terminals as Core Graphics draws them: what to draw for each line, kept until
//! the line changes, and drawn in the view when macOS asks for it.

use std::rc::Rc;

use alacritty_terminal::vte::ansi::Rgb;
use kudari_core::badge::{Image, Sign};
use kudari_core::canvas::{Canvas, Glyphs, Run};
use kudari_core::fonts::{Face, Fonts, Source};
use kudari_core::render::{LinePaints, Paint, Rect};
use kudari_core::screen::Sheet;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGContext, CGImage};

use crate::bitmap::Bitmap;
use crate::fonts::{self, Font, MacFonts};

/// A color from 0 for an `alpha` that shows nothing to 1 for opaque.
pub fn color(rgb: Rgb, alpha: f64) -> CFRetained<CGColor> {
    let part = |channel: u8| f64::from(channel) / 255.0;
    CGColor::new_srgb(part(rgb.r), part(rgb.g), part(rgb.b), alpha)
}

pub fn area(rect: &Rect) -> CGRect {
    CGRect::new(CGPoint::new(rect.x, rect.y), CGSize::new(rect.width, rect.height))
}

/// One thing to draw.
pub enum Stroke {
    Fill(CGRect, CFRetained<CGColor>),
    Glyphs {
        font: Font,
        glyphs: Vec<u16>,
        places: Vec<[f64; 2]>,
        color: CFRetained<CGColor>,
        smooth: bool,
    },
    Image(CGRect, CFRetained<CGImage>),
}

impl Stroke {
    /// Draws it on `context`, whose lines go down.
    pub fn draw(&self, context: &CGContext) {
        match self {
            Self::Fill(rect, color) => {
                CGContext::set_fill_color_with_color(Some(context), Some(color));
                CGContext::fill_rect(Some(context), *rect);
            }
            Self::Glyphs {
                font,
                glyphs,
                places,
                color,
                smooth,
            } => fonts::draw(context, &font.0, glyphs, places, color, *smooth),
            Self::Image(rect, image) => {
                // Core Graphics draws images upright where the lines go up.
                CGContext::save_g_state(Some(context));
                CGContext::translate_ctm(Some(context), rect.origin.x, rect.origin.y + rect.size.height);
                CGContext::scale_ctm(Some(context), 1.0, -1.0);
                let at = CGRect::new(CGPoint::ZERO, rect.size);
                CGContext::draw_image(Some(context), at, Some(image));
                CGContext::restore_g_state(Some(context));
            }
        }
    }
}

/// What lies under the glyphs of a line, its glyphs, and what lies over them.
type Parts = [Vec<Stroke>; 3];

/// The frame of a terminal. What it holds stays the same until it changes, so that the view can
/// keep it to draw it again.
#[derive(Default)]
pub struct Picture {
    ratio: f64,
    paper: Option<Rc<Stroke>>,
    badge: Option<(Image, Option<Rc<Stroke>>)>,
    badged: bool,
    lines: Vec<Option<Rc<Parts>>>,
    /// All lines are there.
    built: bool,
    whole: bool,
    failed: bool,
}

impl Picture {
    /// All of it as it is now.
    pub fn scene(&self) -> Scene {
        let badge = self.badge.as_ref().filter(|_| self.badged);
        Scene {
            paper: self.paper.clone(),
            badge: badge.and_then(|(_, stroke)| stroke.clone()),
            lines: self.lines.iter().flatten().cloned().collect(),
        }
    }
}

/// A frame of a terminal, to draw.
pub struct Scene {
    paper: Option<Rc<Stroke>>,
    badge: Option<Rc<Stroke>>,
    lines: Vec<Rc<Parts>>,
}

impl Scene {
    /// Draws it on `context`, whose lines go down. The glyphs of a line may reach into the next
    /// one, so those of all lines come after what lies under them.
    pub fn draw(&self, context: &CGContext) {
        self.paper
            .iter()
            .chain(&self.badge)
            .for_each(|stroke| stroke.draw(context));
        for layer in 0..3 {
            let parts = self.lines.iter().filter_map(|parts| parts.get(layer));
            parts.flatten().for_each(|stroke| stroke.draw(context));
        }
    }
}

impl Sheet<MacFonts> for Picture {
    fn begin(&mut self, ratio: f64, _: u32) {
        self.built &= self.ratio.to_bits() == ratio.to_bits();
        self.ratio = ratio;
        self.whole = false;
        self.failed = false;
    }

    fn keeps(&self) -> bool {
        self.built
    }

    fn whole(&mut self) {
        self.whole = true;
        self.badged = false;
        self.paper = None;
        self.lines.clear();
    }

    fn background(&mut self, rect: &Rect, paper: Rgb) {
        self.paper = Some(Rc::new(Stroke::Fill(area(rect), color(paper, 1.0))));
    }

    fn badge(&mut self, letters: &MacFonts, sign: &Sign) {
        self.badged = true;
        if self
            .badge
            .as_ref()
            .is_some_and(|(image, _)| image.shows(sign, self.ratio))
        {
            return;
        }
        let mut image = Image::new(letters, sign, self.ratio);
        let stroke = image
            .pixels
            .take()
            .and_then(|pixels| picture(&image, pixels, self.ratio));
        self.badge = Some((image, stroke));
    }

    fn lines(&mut self, glyphs: &mut Glyphs<MacFonts>, paints: &[Paint], lines: &[LinePaints], paper: Option<Rgb>) {
        for line in lines {
            let Ok(index) = usize::try_from(line.line) else {
                continue;
            };
            if self.whole && index >= self.lines.len() {
                self.lines.resize_with(index + 1, || None);
            }
            let Some(kept) = self.lines.get_mut(index) else {
                // A line that the frame before did not have: the screen changed.
                self.failed = true;
                return;
            };
            *kept = Some(Rc::new([&line.under, &line.glyphs, &line.over].map(|range| {
                let mut brush = Brush::default();
                glyphs.draw(paints.get(range.clone()).unwrap_or_default(), paper, &mut brush);
                brush.0
            })));
        }
    }

    fn finish(&mut self) -> bool {
        self.built = !self.failed && (self.whole || self.built);
        self.built
    }

    fn clear(&mut self) {
        self.built = false;
    }
}

/// The badge at its place, whose pixels are those of the screen.
fn picture(image: &Image, pixels: Vec<u32>, ratio: f64) -> Option<Rc<Stroke>> {
    let (width, height) = (image.area.width, image.area.height);
    let bitmap = Bitmap::of(pixels, width as usize, height as usize)?;
    let side = |pixels: u32| f64::from(pixels) / ratio;
    let place = Rect {
        x: side(image.area.left),
        y: side(image.area.top),
        width: side(width),
        height: side(height),
    };
    Some(Rc::new(Stroke::Image(area(&place), bitmap.image()?)))
}

/// Draws the paints of a line as strokes.
#[derive(Default)]
struct Brush(Vec<Stroke>);

impl Brush {
    fn text(&mut self, fonts: &Fonts<MacFonts>, font: &Font, glyphs: &[u32], places: &[[f64; 2]], ink: Rgb) {
        let glyphs = glyphs.iter().filter_map(|glyph| u16::try_from(*glyph).ok()).collect();
        self.0.push(Stroke::Glyphs {
            font: font.clone(),
            glyphs,
            places: places.to_vec(),
            color: color(ink, 1.0),
            smooth: fonts.source().smooth(),
        });
    }
}

impl Canvas<MacFonts> for Brush {
    fn fill(&mut self, rect: &Rect, ink: Rgb, alpha: u8) {
        self.0
            .push(Stroke::Fill(area(rect), color(ink, f64::from(alpha) / 255.0)));
    }

    fn glyphs(&mut self, fonts: &Fonts<MacFonts>, font: &Font, run: &Run) {
        self.text(fonts, font, &run.glyphs, &run.places, run.color);
    }

    fn text(&mut self, fonts: &Fonts<MacFonts>, face: Face, text: &str, (x, y): (f64, f64), ink: Rgb, _: u32) {
        for piece in fonts.source().shape(face, text) {
            let (glyphs, places): (Vec<_>, Vec<_>) = piece
                .glyphs
                .iter()
                .map(|(glyph, (right, down))| (*glyph, [x + right, y + down]))
                .unzip();
            self.text(fonts, &piece.font, &glyphs, &places, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use kudari_core::options::Badge;
    use kudari_core::render::FontStyle;

    use super::*;
    use crate::fonts::tests::choice;

    const WHITE: Rgb = Rgb { r: 255, g: 255, b: 255 };
    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
    const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };
    const HIGH: f64 = 20.0;
    const WIDE: usize = 60;

    fn at(line: i32) -> Rect {
        Rect {
            x: 0.0,
            y: f64::from(line) * HIGH,
            width: 10.0,
            height: HIGH,
        }
    }

    /// A line with a red cell, a letter in blue beside it, and a red shade at the end.
    fn line(line: i32, letter: char) -> Vec<Paint> {
        let shade = Rect { x: 50.0, ..at(line) };
        vec![
            Paint::Fill(at(line), RED),
            Paint::Text {
                x: 20.0,
                y: f64::from(line) * HIGH + 15.0,
                text: letter.into(),
                color: BLUE,
                font: FontStyle::default(),
                behind: None,
            },
            Paint::Shade(shade, RED, 128),
        ]
    }

    struct Desk {
        picture: Picture,
        glyphs: Glyphs<MacFonts>,
    }

    impl Desk {
        fn new() -> Self {
            let mut desk = Self {
                picture: Picture::default(),
                glyphs: Glyphs::new(Fonts::new(MacFonts::new(&choice()))),
            };
            desk.picture.begin(1.0, 0);
            assert!(!desk.picture.keeps());
            desk.picture.whole();
            let paper = Rect {
                x: 0.0,
                y: 0.0,
                width: WIDE as f64,
                height: 3.0 * HIGH,
            };
            desk.picture.background(&paper, WHITE);
            for index in 0..3 {
                desk.write(index, 'T');
            }
            assert!(desk.picture.finish());
            desk
        }

        fn write(&mut self, index: i32, letter: char) {
            let paints = line(index, letter);
            let parts = LinePaints {
                line: index,
                under: 0..1,
                glyphs: 1..2,
                over: 2..3,
            };
            self.picture.lines(&mut self.glyphs, &paints, &[parts], Some(WHITE));
        }

        /// What shows, as rows of pixels.
        fn pixels(&self) -> Vec<Vec<u32>> {
            let bitmap = Bitmap::new(WIDE, 60).unwrap();
            bitmap.flip();
            self.picture.scene().draw(bitmap.context());
            bitmap.pixels().chunks(WIDE).map(<[u32]>::to_vec).collect()
        }
    }

    /// Whether `pixel` is `color` give or take a little, as colors of sRGB may round.
    fn near(pixel: u32, color: u32) -> bool {
        let [one, other] = [pixel, color].map(u32::to_be_bytes);
        one.iter().zip(other).all(|(one, other)| one.abs_diff(other) <= 2)
    }

    #[test]
    fn a_line_shows_its_cells_letters_and_shades() {
        let pixels = Desk::new().pixels();
        for top in [0, 20, 40] {
            assert!(near(pixels[top + 10][5], 0xffff_0000), "{:x}", pixels[top + 10][5]);
            assert!(near(pixels[top + 10][15], u32::MAX));
            assert!(
                near(pixels[top + 10][55], 0xffff_7f7f),
                "half of it lets through what is under it: {:x}",
                pixels[top + 10][55]
            );
            let letter: Vec<u32> = pixels[top..top + 18]
                .iter()
                .flat_map(|row| &row[20..34])
                .copied()
                .collect();
            // Thin strokes of a small letter cover their pixels only in part, so the strongest
            // ink is blue over white: less red and green, and all of the blue.
            let ink = |row: &[u32]| row[20..34].iter().filter(|pixel| !near(**pixel, u32::MAX)).count();
            let rows: Vec<usize> = pixels[top..top + 18].iter().map(|row| ink(row)).collect();
            let [_, red, green, blue] = letter
                .iter()
                .copied()
                .min_by_key(|pixel| pixel >> 8 & 0xffff)
                .unwrap()
                .to_be_bytes();
            assert!(
                red < 0xa0 && red.abs_diff(green) <= 8 && blue >= 0xf0,
                "no blue letter in the line at {top}: the strongest ink is {red:02x}{green:02x}{blue:02x}, by rows {rows:?}"
            );
            let first = rows.iter().position(|count| *count > 0).unwrap();
            let last = rows.iter().rposition(|count| *count > 0).unwrap();
            assert!(rows[first] > rows[last], "{rows:?}");
        }
    }

    #[test]
    fn a_line_that_stays_keeps_its_parts() {
        let mut desk = Desk::new();
        let before = desk.pixels();
        let kept = |desk: &Desk, index: usize| {
            let Stroke::Glyphs { glyphs, .. } = &desk.picture.lines[index].as_ref().unwrap()[1][0] else {
                panic!("glyphs");
            };
            glyphs.as_ptr()
        };
        let pointers: Vec<_> = (0..3).map(|index| kept(&desk, index)).collect();
        desk.picture.begin(1.0, 0);
        assert!(desk.picture.keeps());
        desk.write(1, 'B');
        assert!(desk.picture.finish());
        let after = desk.pixels();
        assert!(after[..20] == before[..20] && after[40..] == before[40..]);
        assert_ne!(after[20..40], before[20..40]);
        assert!(kept(&desk, 0) == pointers[0] && kept(&desk, 1) != pointers[1] && kept(&desk, 2) == pointers[2]);
    }

    #[test]
    fn a_line_that_was_not_there_asks_for_a_whole_frame() {
        let mut desk = Desk::new();
        desk.picture.begin(1.0, 0);
        desk.write(3, 'T');
        assert!(!desk.picture.finish());
        desk.picture.begin(1.0, 0);
        assert!(!desk.picture.keeps());
    }

    #[test]
    fn another_screen_or_none_asks_for_a_whole_frame() {
        let mut desk = Desk::new();
        desk.picture.begin(2.0, 0);
        assert!(!desk.picture.keeps());
        let mut desk = Desk::new();
        desk.picture.clear();
        desk.picture.begin(1.0, 0);
        assert!(!desk.picture.keeps());
    }

    #[test]
    fn a_badge_shows_until_a_frame_has_none() {
        let mut desk = Desk::new();
        let badge = Badge {
            color: "#0000ff".to_owned(),
            text_only: true,
            transparency: 255,
            ..Badge::default()
        };
        let fonts = MacFonts::new(&choice());
        let sign = |text: &str| Sign::new(&fonts, 0, &badge, text, WIDE as f64, 10.0).unwrap();
        let blue = |desk: &Desk| {
            // Right of the letters, where only the badge is.
            let cells = desk.pixels().into_iter().flat_map(|row| row[35..50].to_vec());
            cells.filter(|pixel| near(*pixel, 0xff00_00ff)).count()
        };
        assert_eq!(blue(&desk), 0);
        for text in ["MM", "MM", "WW"] {
            desk.picture.begin(1.0, 0);
            desk.picture.badge(&fonts, &sign(text));
            assert!(desk.picture.finish());
        }
        assert!(blue(&desk) > 10);
        desk.picture.begin(1.0, 0);
        desk.picture.whole();
        desk.write(0, 'T');
        assert_eq!(blue(&desk), 0);
    }
}
