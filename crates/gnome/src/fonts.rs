// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of the terminals, with Pango as for all texts of GNOME.

use gtk::prelude::*;
use gtk::{cairo, pango};
use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign, Size};
use kudari_core::fonts::{Cell, Face, Measures, Piece, Source};
use kudari_core::options::Options;
use kudari_core::paint;
use kudari_core::settings::Settings;

/// The units of Pango in a pixel.
const UNITS: f64 = pango::SCALE as f64;
/// What Pango has for a character that shows nothing.
const EMPTY: u32 = 0x0fff_ffff;
/// The smallest size of a text, in points.
const SMALLEST: i32 = 4;
/// What follows each font, so that a missing one has another with columns in its place.
const FALLBACK: &str = "Monospace";

/// What the fonts of a terminal are made from.
#[derive(Clone, PartialEq)]
pub struct Choice {
    font: pango::FontDescription,
    /// That for emoji, or empty for the one of the desktop.
    emoji: String,
    smooth: bool,
    /// The smoothing of the desktop, and how large it has its texts. Another one after a change.
    pub context: pango::Context,
}

impl Choice {
    /// The fonts of the settings, or that of GNOME, `fixed`, where they name none, `zoom` points
    /// larger, for texts as `context` has them.
    pub fn new(
        settings: &Settings,
        options: &Options,
        zoom: i32,
        fixed: pango::FontDescription,
        context: pango::Context,
    ) -> Self {
        let font = font(&settings.font_family, settings.font_size, zoom, fixed);
        Self {
            font,
            emoji: options.emoji_font.clone(),
            smooth: options.anti_alias,
            context,
        }
    }

    fn description(&self, face: Face) -> pango::FontDescription {
        let mut description = self.font.clone();
        if face == Face::Emoji {
            description = pango::FontDescription::new();
            description.set_family(&self.emoji);
            description.set_size(self.font.size());
        }
        if matches!(face, Face::Bold | Face::BoldItalic) {
            description.set_weight(pango::Weight::Bold);
        }
        if matches!(face, Face::Italic | Face::BoldItalic) {
            description.set_style(pango::Style::Italic);
        }
        description
    }

    /// The size of a cell at `ratio` pixels of the screen for each of the interface.
    pub fn cell(&self, spacing: i32, ratio: f64) -> Cell {
        let description = self.description(Face::Regular);
        let metrics = self.context.metrics(Some(&description), None);
        let advance = pieces(&self.context, &description, "M")
            .into_iter()
            .next()
            .map_or(0, |(_, width)| width);
        let ascent = f64::from(metrics.ascent()) / UNITS;
        let measures = Measures {
            advance: f64::from(advance) / UNITS,
            height: ascent + f64::from(metrics.descent()) / UNITS,
            ascent,
        };
        Cell::new(measures, spacing.into(), ratio)
    }

    /// A text on one line in this font.
    pub fn layout(&self, text: &str) -> pango::Layout {
        layout(&self.context, &self.description(Face::Regular), text)
    }

    /// How wide and high a text in this font is.
    pub fn text_size(&self, text: &str) -> (f64, f64) {
        size(&self.layout(text))
    }
}

/// The font `family` in a size of `points`, each from `fixed` if the user chose none, and `zoom`
/// points larger.
fn font(family: &str, points: i32, zoom: i32, fixed: pango::FontDescription) -> pango::FontDescription {
    let size = if points > 0 {
        points * pango::SCALE
    } else {
        fixed.size()
    };
    let mut font = fixed;
    if !family.is_empty() {
        font = pango::FontDescription::new();
        font.set_family(family);
    }
    let family = font.family().unwrap_or_default();
    font.set_family(&format!("{family},{FALLBACK}"));
    font.set_size((size + zoom * pango::SCALE).max(SMALLEST * pango::SCALE));
    font
}

fn layout(context: &pango::Context, description: &pango::FontDescription, text: &str) -> pango::Layout {
    let layout = pango::Layout::new(context);
    layout.set_font_description(Some(description));
    layout.set_single_paragraph_mode(true);
    layout.set_text(text);
    layout
}

fn size(layout: &pango::Layout) -> (f64, f64) {
    let (width, height) = layout.size();
    (f64::from(width) / UNITS, f64::from(height) / UNITS)
}

/// The fonts of a text laid out on one line, each with its glyphs and how wide those are.
fn pieces(context: &pango::Context, description: &pango::FontDescription, text: &str) -> Vec<(Piece<Font>, i32)> {
    // No other text begins or ends as these do, and Pango reads up to a zero.
    if text.is_empty() || text.contains('\0') {
        return Vec::new();
    }
    context.set_font_description(description);
    let mut start = 0;
    let mut pieces = Vec::new();
    for item in pango::itemize(context, text, 0, text.len() as i32, &pango::AttrList::new(), None) {
        let (from, length) = (item.offset().max(0) as usize, item.length().max(0) as usize);
        let Some(part) = text.get(from..from + length) else {
            continue;
        };
        let mut shaped = pango::GlyphString::new();
        pango::shape(part, item.analysis(), &mut shaped);
        let mut width = 0;
        let mut glyphs = Vec::new();
        let Some(sample) = shaped.glyph_info().first().copied() else {
            continue;
        };
        for info in shaped.glyph_info() {
            let geometry = info.geometry();
            if info.glyph() != EMPTY {
                let place = |offset: i32| f64::from(offset) / UNITS;
                glyphs.push((
                    info.glyph(),
                    (place(start + width + geometry.x_offset()), place(geometry.y_offset())),
                ));
            }
            width += geometry.width();
        }
        start += width;
        let font = Font {
            loaded: item.analysis().font(),
            description: description.clone(),
            sample,
        };
        pieces.push((Piece { font, glyphs }, width));
    }
    pieces
}

/// A font as Pango has it, and what it was asked for.
#[derive(Clone)]
pub struct Font {
    pub loaded: pango::Font,
    description: pango::FontDescription,
    /// One of its glyphs, which also tells whether they have colors.
    sample: pango::GlyphInfo,
}

/// The fonts of a terminal.
pub struct GnomeFonts {
    choice: Choice,
}

impl GnomeFonts {
    pub fn new(choice: &Choice) -> Self {
        let mut choice = choice.clone();
        if !choice.smooth
            && let Some(map) = choice.context.font_map()
            && let Ok(mut options) = cairo::FontOptions::new()
        {
            let resolution = pangocairo::functions::context_get_resolution(&choice.context);
            options.set_antialias(cairo::Antialias::None);
            choice.context = map.create_context();
            pangocairo::functions::context_set_resolution(&choice.context, resolution);
            pangocairo::functions::context_set_font_options(&choice.context, Some(&options));
        }
        Self { choice }
    }

    fn pieces(&self, description: &pango::FontDescription, text: &str) -> Vec<Piece<Font>> {
        let pieces = pieces(&self.choice.context, description, text).into_iter();
        pieces.map(|(piece, _)| piece).collect()
    }

    /// The font of a badge.
    fn badge(&self, lettering: &Lettering) -> pango::FontDescription {
        let mut description = self.choice.description(Face::Regular);
        if !lettering.family.is_empty() {
            description.set_family(&lettering.family);
        }
        match lettering.size {
            Size::Points(points) => description.set_size(points.max(1) * pango::SCALE),
            Size::Pixels(pixels) => description.set_absolute_size(f64::from(pixels.max(1)) * UNITS),
        }
        description
    }
}

impl Source for GnomeFonts {
    type Font = Font;

    fn font(&self, face: Face) -> Option<Font> {
        if face == Face::Emoji && self.choice.emoji.is_empty() {
            return None;
        }
        let description = self.choice.description(face);
        let font = self.choice.context.load_font(&description)?;
        let any = if face == Face::Emoji { "\u{1f600}" } else { "M" };
        // The first of its fonts that has it, where the one asked for is none for text.
        let sample = self.pieces(&description, any).into_iter().next()?.font.sample;
        Some(Font {
            loaded: font,
            description,
            sample,
        })
    }

    /// None also where GNOME would rather take another font that has it, as for an emoji.
    fn glyph(&self, font: &Font, character: char) -> Option<u32> {
        let pieces = self.pieces(&font.description, character.encode_utf8(&mut [0; 4]));
        let [piece] = pieces.as_slice() else {
            return None;
        };
        match piece.glyphs.as_slice() {
            [(glyph, place)] if self.same(&piece.font, font) && *place == (0.0, 0.0) => {
                (glyph & pango::GLYPH_UNKNOWN_FLAG == 0).then_some(*glyph)
            }
            _ => None,
        }
    }

    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Font>> {
        self.pieces(&self.choice.description(face), text)
    }

    fn same(&self, one: &Font, other: &Font) -> bool {
        one.loaded == other.loaded
    }

    /// GTK mixes its texts as they are, without a correction.
    fn corrects(&self, _: &Font, _: f64) -> bool {
        false
    }

    fn raster(&self, font: &Font, glyph: u32, spot: Spot) -> Raster {
        raster(font, glyph, spot).unwrap_or_default()
    }
}

/// Glyphs of a font at `places`, each with its point from that where they are drawn, in the pixels
/// of the interface.
pub fn glyph_string(font: &Font, glyphs: &[u32], places: &[[f64; 2]]) -> pango::GlyphString {
    let mut string = pango::GlyphString::new();
    string.set_size(glyphs.len().min(places.len()) as i32);
    let units = |at: f64| (at * UNITS).round() as i32;
    for ((info, glyph), [x, y]) in string.glyph_info_mut().iter_mut().zip(glyphs).zip(places) {
        // All that Pango knows of a glyph: its memory is not clean before.
        *info = font.sample;
        info.set_glyph(*glyph);
        let geometry = info.geometry_mut();
        geometry.set_width(0);
        geometry.set_x_offset(units(*x));
        geometry.set_y_offset(units(*y));
    }
    string
}

/// Draws a glyph as an image, for the badge.
fn raster(font: &Font, glyph: u32, spot: Spot) -> Option<Raster> {
    let (ink, _) = font.loaded.glyph_extents(glyph);
    // Where the point stands within its pixel.
    let within = |place: f64, pixel: i32| place * spot.ratio - f64::from(pixel);
    let (x, y) = (within(spot.place.0, spot.pixel.0), within(spot.place.1, spot.pixel.1));
    // A pixel more on each side, for its smooth edges.
    let edge = |at: f64, from: i32| at + f64::from(from) / UNITS * spot.ratio;
    let (left, top) = (edge(x, ink.x()).floor() - 1.0, edge(y, ink.y()).floor() - 1.0);
    let width = (edge(x, ink.x() + ink.width()).ceil() + 1.0 - left) as i32;
    let height = (edge(y, ink.y() + ink.height()).ceil() + 1.0 - top) as i32;
    if ink.width() <= 0 || ink.height() <= 0 {
        return None;
    }
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let pen = cairo::Context::new(&surface).ok()?;
        pen.set_source_rgb(1.0, 1.0, 1.0);
        pen.translate(x - left, y - top);
        pen.scale(spot.ratio, spot.ratio);
        let mut string = glyph_string(font, &[glyph], &[[0.0, 0.0]]);
        pangocairo::functions::show_glyph_string(&pen, &font.loaded, &mut string);
    }
    let stride = surface.stride().max(4) as usize;
    let data = surface.data().ok()?;
    let line = |line: &[u8]| -> Vec<u32> {
        let pixels = line.as_chunks::<4>().0.iter().take(width as usize);
        pixels.map(|pixel| u32::from_ne_bytes(*pixel)).collect()
    };
    let pixels: Vec<u32> = data.chunks(stride).take(height as usize).flat_map(line).collect();
    let own_colors = pixels.iter().any(|pixel| {
        let [alpha, rest @ ..] = pixel.to_be_bytes();
        rest.iter().any(|channel| *channel != alpha)
    });
    Some(Raster {
        left: left as i32,
        top: top as i32,
        width: width as u32,
        pixels,
        own_colors,
    })
}

impl Letters for GnomeFonts {
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
        size(&layout(&self.choice.context, &self.badge(lettering), text))
    }

    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
        let description = self.badge(&sign.lettering);
        let ascent = layout(&self.choice.context, &description, &sign.text).baseline();
        let pieces = self.pieces(&description, &sign.text);
        paint::sign(self, &pieces, f64::from(ascent) / UNITS, sign, room, ratio)
    }
}

#[cfg(test)]
pub mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{LazyLock, Mutex};

    use super::*;

    type Test = Box<dyn FnOnce() + Send>;

    /// The tests run on many threads, but GTK and Pango are for one only.
    pub fn on_the_thread_of_gtk(test: impl FnOnce() + Send + 'static) {
        static THREAD: LazyLock<Mutex<Sender<Test>>> = LazyLock::new(|| {
            let (sender, tests) = channel::<Test>();
            std::thread::spawn(move || tests.into_iter().for_each(|test| test()));
            Mutex::new(sender)
        });
        let (sender, end) = channel();
        let test = Box::new(move || {
            let _ = sender.send(catch_unwind(AssertUnwindSafe(test)));
        });
        THREAD.lock().unwrap().send(test).unwrap();
        if let Err(panic) = end.recv().unwrap() {
            resume_unwind(panic);
        }
    }

    /// With the fonts of the system, whichever it has.
    pub fn choice() -> Choice {
        Choice {
            font: pango::FontDescription::from_string("Monospace 12"),
            emoji: String::new(),
            smooth: true,
            context: pangocairo::FontMap::default().create_context(),
        }
    }

    fn raster(fonts: &GnomeFonts, text: &str, ratio: f64) -> Raster {
        let piece = fonts.shape(Face::Regular, text).remove(0);
        let spot = Spot {
            place: (4.0, 20.0),
            pixel: ((4.0 * ratio) as i32, (20.0 * ratio) as i32),
            ratio,
        };
        fonts.raster(&piece.font, piece.glyphs[0].0, spot)
    }

    fn lettering(size: Size) -> Lettering {
        Lettering {
            family: String::new(),
            size,
            terminal_font: 0,
        }
    }

    #[test]
    fn a_cell_grows_with_the_font() {
        on_the_thread_of_gtk(|| {
            let small = choice();
            let large = Choice {
                font: pango::FontDescription::from_string("Monospace 24"),
                ..choice()
            };
            let (small, large) = (small.cell(0, 1.0), large.cell(0, 1.0));
            assert!(small.width > 4.0 && small.height > small.width);
            assert!(large.width > small.width && large.height > small.height);
        });
    }

    #[test]
    fn the_font_of_gnome_stands_in_for_one_of_the_settings() {
        let font = |family, points, zoom| {
            let fixed = pango::FontDescription::from_string("Adwaita Mono Medium 10.5");
            super::font(family, points, zoom, fixed).to_str()
        };
        assert_eq!(font("", 0, 0), "Adwaita Mono,Monospace Medium 10.5");
        assert_eq!(font("", 0, 2), "Adwaita Mono,Monospace Medium 12.5");
        assert_eq!(font("", 0, -20), "Adwaita Mono,Monospace Medium 4");
        assert_eq!(font("", 14, 0), "Adwaita Mono,Monospace Medium 14");
        assert_eq!(font("Hack", 0, 0), "Hack,Monospace 10.5");
    }

    #[test]
    fn a_letter_has_pixels_over_its_baseline() {
        on_the_thread_of_gtk(|| {
            let raster = raster(&GnomeFonts::new(&choice()), "A", 1.0);
            assert!(!raster.own_colors && raster.width > 4);
            let high = raster.pixels.len() as i32 / raster.width as i32;
            assert!(raster.top < -8 && raster.top + high <= 2, "{} {high}", raster.top);
            assert!(raster.pixels.contains(&u32::MAX), "nowhere opaque");
        });
    }

    #[test]
    fn a_finer_screen_gets_more_pixels() {
        on_the_thread_of_gtk(|| {
            let fonts = GnomeFonts::new(&choice());
            assert!(raster(&fonts, "A", 2.0).width > raster(&fonts, "A", 1.0).width + 4);
        });
    }

    #[test]
    fn letters_have_hard_edges_without_smoothing() {
        on_the_thread_of_gtk(|| {
            let is_soft = |smooth| {
                let fonts = GnomeFonts::new(&Choice { smooth, ..choice() });
                let raster = raster(&fonts, "S", 1.0);
                raster.pixels.iter().any(|pixel| *pixel != 0 && *pixel != u32::MAX)
            };
            assert!(is_soft(true) && !is_soft(false));
        });
    }

    #[test]
    fn an_emoji_keeps_its_colors() {
        on_the_thread_of_gtk(|| {
            assert!(raster(&GnomeFonts::new(&choice()), "\u{1f600}", 1.0).own_colors);
        });
    }

    #[test]
    fn a_glyph_is_that_of_the_font_itself() {
        on_the_thread_of_gtk(|| {
            let fonts = GnomeFonts::new(&choice());
            let font = fonts.font(Face::Regular).unwrap();
            assert!(fonts.glyph(&font, 'A').is_some());
            assert_ne!(fonts.glyph(&font, 'A'), fonts.glyph(&font, 'B'));
            // Of another font, of no font, and what no text can hold.
            for other in ['\u{1f600}', '\u{10fffd}', '\0'] {
                assert_eq!(fonts.glyph(&font, other), None, "{other:?}");
            }
            let bold = fonts.font(Face::Bold).unwrap();
            assert!(fonts.same(&font, &fonts.font(Face::Regular).unwrap()) && !fonts.same(&font, &bold));
            assert!(fonts.font(Face::Emoji).is_none(), "the one of the desktop");
        });
    }

    #[test]
    fn a_text_goes_on_in_other_fonts() {
        on_the_thread_of_gtk(|| {
            let pieces = GnomeFonts::new(&choice()).shape(Face::Regular, "ab\u{1f600}c");
            assert_eq!(pieces.len(), 3);
            let places: Vec<f64> = pieces
                .iter()
                .flat_map(|piece| &piece.glyphs)
                .map(|(_, at)| at.0)
                .collect();
            assert_eq!(places.len(), 4);
            assert!(
                places[0] == 0.0 && places.is_sorted_by(|one, next| one < next),
                "{places:?}"
            );
        });
    }

    #[test]
    fn glyphs_lie_at_their_places() {
        on_the_thread_of_gtk(|| {
            let fonts = GnomeFonts::new(&choice());
            let font = fonts.font(Face::Regular).unwrap();
            let glyphs = ['A', 'B'].map(|letter| fonts.glyph(&font, letter).unwrap());
            let string = glyph_string(&font, &glyphs, &[[1.5, 20.0], [11.5, 20.0]]);
            let found: Vec<_> = string
                .glyph_info()
                .iter()
                .map(|info| {
                    let geometry = info.geometry();
                    (info.glyph(), geometry.width(), geometry.x_offset(), geometry.y_offset())
                })
                .collect();
            let unit = pango::SCALE;
            assert_eq!(
                found,
                [
                    (glyphs[0], 0, unit * 3 / 2, unit * 20),
                    (glyphs[1], 0, unit * 23 / 2, unit * 20)
                ]
            );
        });
    }

    #[test]
    fn a_badge_has_the_size_that_the_settings_name() {
        on_the_thread_of_gtk(|| {
            let fonts = GnomeFonts::new(&choice());
            let high = |size| Letters::size(&fonts, &lettering(size), "Badge").1;
            assert!(high(Size::Points(24)) > high(Size::Points(12)));
            assert!((40.0..80.0).contains(&high(Size::Pixels(40))));
        });
    }
}
