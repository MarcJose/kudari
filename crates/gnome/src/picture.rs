// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The frames of the terminals as GTK takes them: parts of a picture that it draws itself. Those of
//! a line stay until the line changes, so GTK sees which ones to draw anew.

use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use kudari_core::badge::{Image, Sign};
use kudari_core::canvas::{Canvas, Glyphs, Run};
use kudari_core::fonts::{Face, Fonts, Source};
use kudari_core::render::{LinePaints, Paint, Rect};
use kudari_core::screen::Sheet;

use alacritty_terminal::vte::ansi::Rgb;

use crate::fonts::{Font, GnomeFonts, glyph_string};

/// A color from 0 for an `alpha` that shows nothing to 1 for opaque.
pub fn color(rgb: Rgb, alpha: f32) -> gdk::RGBA {
    let part = |channel: u8| f32::from(channel) / 255.0;
    gdk::RGBA::new(part(rgb.r), part(rgb.g), part(rgb.b), alpha)
}

pub fn area(rect: &Rect) -> graphene::Rect {
    graphene::Rect::new(rect.x as f32, rect.y as f32, rect.width as f32, rect.height as f32)
}

/// What lies under the glyphs of a line, its glyphs, and what lies over them.
type Parts = [Vec<gsk::RenderNode>; 3];

/// The frame of a terminal.
#[derive(Default)]
pub struct Picture {
    ratio: f64,
    paper: Option<gsk::RenderNode>,
    badge: Option<(Image, Option<gsk::RenderNode>)>,
    badged: bool,
    lines: Vec<Option<Parts>>,
    /// All lines are there.
    built: bool,
    whole: bool,
    failed: bool,
}

impl Picture {
    /// All of it as one part. The glyphs of a line may reach into the next one, so those of all
    /// lines come after what lies under them.
    pub fn node(&self) -> gsk::RenderNode {
        let badge = self.badge.as_ref().filter(|_| self.badged);
        let mut nodes: Vec<gsk::RenderNode> = self.paper.iter().cloned().collect();
        nodes.extend(badge.and_then(|(_, node)| node.clone()));
        for layer in 0..3 {
            let parts = self.lines.iter().flatten().filter_map(|parts| parts.get(layer));
            nodes.extend(parts.flatten().cloned());
        }
        gsk::ContainerNode::new(&nodes).upcast()
    }
}

impl Sheet<GnomeFonts> for Picture {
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
        self.paper = Some(gsk::ColorNode::new(&color(paper, 1.0), &area(rect)).upcast());
    }

    fn badge(&mut self, letters: &GnomeFonts, sign: &Sign) {
        self.badged = true;
        if self
            .badge
            .as_ref()
            .is_some_and(|(image, _)| image.shows(sign, self.ratio))
        {
            return;
        }
        let mut image = Image::new(letters, sign, self.ratio);
        let node = image.pixels.take().map(|pixels| picture(&image, &pixels, self.ratio));
        self.badge = Some((image, node));
    }

    fn lines(&mut self, glyphs: &mut Glyphs<GnomeFonts>, paints: &[Paint], lines: &[LinePaints], paper: Option<Rgb>) {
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
            *kept = Some([&line.under, &line.glyphs, &line.over].map(|range| {
                let mut brush = Brush::default();
                glyphs.draw(paints.get(range.clone()).unwrap_or_default(), paper, &mut brush);
                brush.0
            }));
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
fn picture(image: &Image, pixels: &[u32], ratio: f64) -> gsk::RenderNode {
    let bytes: Vec<u8> = pixels.iter().flat_map(|pixel| pixel.to_be_bytes()).collect();
    let (width, height) = (image.area.width, image.area.height);
    let texture = gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::A8r8g8b8Premultiplied,
        &glib::Bytes::from_owned(bytes),
        width as usize * 4,
    );
    let side = |pixels: u32| f64::from(pixels) / ratio;
    let place = Rect {
        x: side(image.area.left),
        y: side(image.area.top),
        width: side(width),
        height: side(height),
    };
    gsk::TextureNode::new(&texture, &area(&place)).upcast()
}

/// Draws the paints of a line as parts of the picture.
#[derive(Default)]
struct Brush(Vec<gsk::RenderNode>);

impl Brush {
    fn text(&mut self, font: &Font, glyphs: &[u32], places: &[[f64; 2]], ink: Rgb) {
        let string = glyph_string(font, glyphs, places);
        let node = gsk::TextNode::new(&font.loaded, &string, &color(ink, 1.0), &graphene::Point::zero());
        self.0.extend(node.map(gsk::TextNode::upcast));
    }
}

impl Canvas<GnomeFonts> for Brush {
    fn fill(&mut self, rect: &Rect, ink: Rgb, alpha: u8) {
        let ink = color(ink, f32::from(alpha) / 255.0);
        self.0.push(gsk::ColorNode::new(&ink, &area(rect)).upcast());
    }

    fn glyphs(&mut self, _: &Fonts<GnomeFonts>, font: &Font, run: &Run) {
        self.text(font, &run.glyphs, &run.places, run.color);
    }

    fn text(&mut self, fonts: &Fonts<GnomeFonts>, face: Face, text: &str, (x, y): (f64, f64), ink: Rgb, _: u32) {
        for piece in fonts.source().shape(face, text) {
            let (glyphs, places): (Vec<_>, Vec<_>) = piece
                .glyphs
                .iter()
                .map(|(glyph, (right, down))| (*glyph, [x + right, y + down]))
                .unzip();
            self.text(&piece.font, &glyphs, &places, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use gtk::cairo;
    use kudari_core::options::Badge;
    use kudari_core::render::FontStyle;

    use super::*;
    use crate::fonts::tests::{choice, on_the_thread_of_gtk};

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
        glyphs: Glyphs<GnomeFonts>,
    }

    impl Desk {
        fn new() -> Self {
            let mut desk = Self {
                picture: Picture::default(),
                glyphs: Glyphs::new(Fonts::new(GnomeFonts::new(&choice()))),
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
                desk.write(index, 'A');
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
            let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, WIDE as i32, 60).unwrap();
            self.picture.node().draw(&cairo::Context::new(&surface).unwrap());
            let stride = surface.stride() as usize;
            let data = surface.data().unwrap();
            let row = |row: &[u8]| {
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| u32::from_ne_bytes(*pixel))
                    .collect()
            };
            data.chunks(stride).map(row).collect()
        }
    }

    #[test]
    fn a_line_shows_its_cells_letters_and_shades() {
        on_the_thread_of_gtk(|| {
            let pixels = Desk::new().pixels();
            for top in [0, 20, 40] {
                assert_eq!(pixels[top + 10][5], 0xffff_0000);
                assert_eq!(pixels[top + 10][15], u32::MAX);
                assert_eq!(
                    pixels[top + 10][55],
                    0xffff_7f7f,
                    "half of it lets through what is under it"
                );
                let letter: Vec<u32> = pixels[top..top + 18]
                    .iter()
                    .flat_map(|row| &row[20..34])
                    .copied()
                    .collect();
                assert!(letter.contains(&0xff00_00ff), "no blue letter in the line at {top}");
            }
        });
    }

    #[test]
    fn a_line_that_stays_keeps_its_parts() {
        on_the_thread_of_gtk(|| {
            let mut desk = Desk::new();
            let before = (desk.pixels(), desk.picture.lines.clone());
            desk.picture.begin(1.0, 0);
            assert!(desk.picture.keeps());
            desk.write(1, 'B');
            assert!(desk.picture.finish());
            let after = desk.pixels();
            assert!(after[..20] == before.0[..20] && after[40..] == before.0[40..]);
            assert_ne!(after[20..40], before.0[20..40]);
            // The very same ones, by which GTK knows what to leave.
            let is_kept = |index: usize| {
                let [one, next] =
                    [&before.1, &desk.picture.lines].map(|lines| lines[index].as_ref().unwrap()[1][0].as_ptr());
                one == next
            };
            assert!(is_kept(0) && !is_kept(1) && is_kept(2));
        });
    }

    #[test]
    fn a_line_that_was_not_there_asks_for_a_whole_frame() {
        on_the_thread_of_gtk(|| {
            let mut desk = Desk::new();
            desk.picture.begin(1.0, 0);
            desk.write(3, 'A');
            assert!(!desk.picture.finish());
            desk.picture.begin(1.0, 0);
            assert!(!desk.picture.keeps());
        });
    }

    #[test]
    fn another_screen_or_none_asks_for_a_whole_frame() {
        on_the_thread_of_gtk(|| {
            let mut desk = Desk::new();
            desk.picture.begin(1.25, 0);
            assert!(!desk.picture.keeps());
            let mut desk = Desk::new();
            desk.picture.clear();
            desk.picture.begin(1.0, 0);
            assert!(!desk.picture.keeps());
        });
    }

    #[test]
    fn a_badge_shows_until_a_frame_has_none() {
        on_the_thread_of_gtk(|| {
            let mut desk = Desk::new();
            let badge = Badge {
                color: "#0000ff".to_owned(),
                text_only: true,
                transparency: 255,
                ..Badge::default()
            };
            let sign = |text: &str| Sign::new(&GnomeFonts::new(&choice()), 0, &badge, text, WIDE as f64, 10.0).unwrap();
            let blue = |desk: &Desk| {
                // Right of the letters, where only the badge is.
                let cells = desk.pixels().into_iter().flat_map(|row| row[35..50].to_vec());
                cells.filter(|pixel| *pixel == 0xff00_00ff).count()
            };
            assert_eq!(blue(&desk), 0);
            let mut show = |text: &str| {
                desk.picture.begin(1.0, 0);
                desk.picture.badge(&GnomeFonts::new(&choice()), &sign(text));
                assert!(desk.picture.finish());
                desk.picture.badge.as_ref().and_then(|(_, node)| node.clone()).unwrap()
            };
            let (first, again, other) = (show("MM"), show("MM"), show("WW"));
            assert!(first.as_ptr() == again.as_ptr() && first.as_ptr() != other.as_ptr());
            assert!(blue(&desk) > 10);
            desk.picture.begin(1.0, 0);
            desk.picture.whole();
            desk.write(0, 'A');
            assert_eq!(blue(&desk), 0);
        });
    }
}
