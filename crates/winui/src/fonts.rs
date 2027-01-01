// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of `DirectWrite` for [`kudari_core::fonts`].

use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign, Size};
use kudari_core::fonts::{Cell, Face, Measures, Piece, Source};
use kudari_core::paint::{self, Ink};
use kudari_core::settings::Settings;
use windows::Win32::Graphics::DirectWrite::IDWriteFontFace5;
use windows_numerics::Vector2;
use windows_text::{FontCollection, FontFace, FontStyle, FontWeight, GlyphRun, TextFormat, TextLayout, WordWrapping};

/// Room for a text that stays on one line.
const WIDE: f32 = 100_000.0;

/// The fonts of Windows for terminals, the one that Kudari uses without a setting first.
const USUAL: [&str; 2] = ["Consolas", "Courier New"];

/// The size of the font where the settings have none, in points.
const POINTS: i32 = 10;

/// What the fonts of a terminal are made from; others need others.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    family: String,
    /// In pixels of the interface.
    size: f32,
    emoji: String,
    anti_alias: bool,
}

impl Choice {
    /// The fonts of the settings, `zoom` points larger.
    pub fn new(settings: &Settings, options: &kudari_core::terminal::Options, zoom: i32) -> Self {
        let points = if settings.font_size > 0 {
            settings.font_size
        } else {
            POINTS
        };
        let fonts = FontCollection::system();
        let has = |family: &str| fonts.find(family, FontWeight::NORMAL, FontStyle::Normal).is_some();
        let family = if has(&settings.font_family) {
            settings.font_family.clone()
        } else {
            USUAL
                .into_iter()
                .find(|family| has(family))
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            family,
            size: pixels((points + zoom).max(4)),
            emoji: options.emoji_font.clone(),
            anti_alias: options.anti_alias,
        }
    }

    /// The size of a cell at `ratio` pixels of the screen for each of the interface.
    pub fn cell(&self, spacing: i32, ratio: f64) -> Cell {
        Cell::new(measures(&self.family, self.size), spacing.into(), ratio)
    }

    /// The font for a text beside the terminal, as that of an input method.
    pub fn format(&self) -> TextFormat {
        format(&self.family, self.size, false, false)
    }
}

/// The fonts with a fixed width, for the settings.
pub fn fixed() -> Vec<String> {
    let fonts = FontCollection::system();
    let mut families = fonts.family_names();
    families.retain(|family| {
        fonts
            .find(family, FontWeight::NORMAL, FontStyle::Normal)
            .is_some_and(|face| {
                let advance = |character| {
                    let glyph = face.glyph_index(character)?;
                    Some(face.glyph_metrics(glyph).advance_width)
                };
                advance('M').is_some_and(|wide| wide > 0 && advance('i') == Some(wide) && advance(' ') == Some(wide))
            })
    });
    families.sort();
    families
}

/// Points at the 96 dots an inch that a pixel of the interface stands for.
fn pixels(points: i32) -> f32 {
    points as f32 * 96.0 / 72.0
}

fn measures(family: &str, size: f32) -> Measures {
    let face = FontCollection::system().find(family, FontWeight::NORMAL, FontStyle::Normal);
    let Some(face) = face else {
        let size = f64::from(size);
        return Measures {
            advance: size * 0.6,
            height: size * 1.2,
            ascent: size,
        };
    };
    let metrics = face.metrics();
    let of = |units: u32| f64::from(units) * f64::from(size) / f64::from(metrics.design_units_per_em.max(1));
    let wide = face
        .glyph_index('M')
        .map_or(0, |glyph| face.glyph_metrics(glyph).advance_width);
    Measures {
        advance: of(wide),
        height: of(u32::from(metrics.ascent) + u32::from(metrics.descent)),
        ascent: of(metrics.ascent.into()),
    }
}

fn format(family: &str, size: f32, bold: bool, italic: bool) -> TextFormat {
    let weight = if bold { FontWeight::BOLD } else { FontWeight::NORMAL };
    let style = if italic { FontStyle::Italic } else { FontStyle::Normal };
    TextFormat::new(family, size)
        .with_weight(weight)
        .with_style(style)
        .with_word_wrapping(WordWrapping::NoWrap)
}

/// A font in the size that the platform gave a text.
#[derive(Clone)]
pub struct Font {
    face: FontFace,
    size: f32,
}

/// The fonts of a terminal.
pub struct WindowsFonts {
    choice: Choice,
}

impl WindowsFonts {
    pub fn new(choice: &Choice) -> Self {
        Self { choice: choice.clone() }
    }

    fn format(&self, face: Face) -> TextFormat {
        let (family, size) = (&self.choice.family, self.choice.size);
        match face {
            Face::Regular => format(family, size, false, false),
            Face::Bold => format(family, size, true, false),
            Face::Italic => format(family, size, false, true),
            Face::BoldItalic => format(family, size, true, true),
            Face::Emoji => format(&self.choice.emoji, size, false, false),
        }
    }

    /// The images of a glyph with their colors, or none for that of the text, with its pen at
    /// `x`, `y` within a pixel of the screen.
    fn images(&self, font: &Font, glyph: u32, (x, y): (f32, f32), ratio: f64) -> Vec<(Raster, Option<Ink>)> {
        let size = font.size * ratio as f32;
        let draw = |glyph: u16| {
            let image = font.face.rasterize(glyph, size, Vector2::new(x, y))?;
            let sharp = |alpha: u8| if alpha > 127 { 255 } else { 0 };
            let alpha = |alpha: &u8| if self.choice.anti_alias { *alpha } else { sharp(*alpha) };
            Some(Raster {
                left: image.left,
                top: image.top,
                width: image.width,
                // White, with the alpha multiplied in.
                pixels: image
                    .data
                    .iter()
                    .map(|cover| u32::from_be_bytes([alpha(cover); 4]))
                    .collect(),
                own_colors: false,
            })
        };
        let glyph = glyph as u16;
        match font.face.color_layers(glyph) {
            Some(layers) => layers
                .into_iter()
                .filter_map(|layer| Some((draw(layer.glyph)?, Some(layer.color.unwrap_or([1.0; 4])))))
                .collect(),
            None => draw(glyph).map(|image| (image, None)).into_iter().collect(),
        }
    }
}

impl Source for WindowsFonts {
    type Font = Font;

    fn font(&self, face: Face) -> Option<Font> {
        let (family, bold, italic) = match face {
            Face::Regular => (&self.choice.family, false, false),
            Face::Bold => (&self.choice.family, true, false),
            Face::Italic => (&self.choice.family, false, true),
            Face::BoldItalic => (&self.choice.family, true, true),
            Face::Emoji => (&self.choice.emoji, false, false),
        };
        if family.is_empty() {
            return None;
        }
        let weight = if bold { FontWeight::BOLD } else { FontWeight::NORMAL };
        let style = if italic { FontStyle::Italic } else { FontStyle::Normal };
        Some(Font {
            face: FontCollection::system().find(family, weight, style)?,
            size: self.choice.size,
        })
    }

    fn glyph(&self, font: &Font, character: char) -> Option<u32> {
        font.face.glyph_index(character).map(u32::from)
    }

    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Font>> {
        pieces(&TextLayout::new(text, &self.format(face), WIDE, WIDE))
    }

    /// `DirectWrite` may give two objects for one font.
    fn same(&self, one: &Font, other: &Font) -> bool {
        if one.size.to_bits() != other.size.to_bits() {
            return false;
        }
        one.face == other.face
            || one
                .face
                .to_interface::<IDWriteFontFace5>()
                .and_then(|face| Ok((face, other.face.to_interface::<IDWriteFontFace5>()?)))
                // SAFETY: both fonts live through the call.
                .is_ok_and(|(one, other)| unsafe { one.Equals(&other) }.as_bool())
    }

    /// The correction of Windows goes by the color of the text alone; the shader has it.
    fn corrects(&self, _: &Font, _: f64) -> bool {
        false
    }

    fn raster(&self, font: &Font, glyph: u32, spot: Spot) -> Raster {
        // Where the pen stands within its pixel.
        let part = |place: f64, pixel: i32| (place * spot.ratio - f64::from(pixel)) as f32;
        let pen = (part(spot.place.0, spot.pixel.0), part(spot.place.1, spot.pixel.1));
        paint::joined(&self.images(font, glyph, pen, spot.ratio))
    }
}

/// The glyphs of a text, from its start on the baseline.
fn pieces(layout: &TextLayout) -> Vec<Piece<Font>> {
    let base = baseline(layout);
    let piece = |run: GlyphRun| Piece {
        glyphs: run
            .glyphs
            .iter()
            .map(|glyph| {
                let place = (glyph.position.x.into(), (glyph.position.y - base).into());
                (glyph.id.into(), place)
            })
            .collect(),
        font: Font {
            face: run.font_face,
            size: run.font_size,
        },
    };
    layout.glyph_runs().into_iter().map(piece).collect()
}

/// How far the baseline of the first line is below its top.
fn baseline(layout: &TextLayout) -> f32 {
    layout.line_metrics().first().map_or(0.0, |line| line.baseline)
}

impl WindowsFonts {
    fn badge(&self, lettering: &Lettering) -> TextFormat {
        let family = if lettering.family.is_empty() {
            &self.choice.family
        } else {
            &lettering.family
        };
        let size = match lettering.size {
            Size::Points(points) => pixels(points),
            Size::Pixels(size) => size as f32,
        };
        format(family, size.max(1.0), false, false)
    }
}

impl Letters for WindowsFonts {
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
        let metrics = TextLayout::new(text, &self.badge(lettering), WIDE, WIDE).metrics();
        (
            metrics.width_including_trailing_whitespace.into(),
            metrics.height.into(),
        )
    }

    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
        let layout = TextLayout::new(&sign.text, &self.badge(&sign.lettering), WIDE, WIDE);
        paint::sign(self, &pieces(&layout), baseline(&layout).into(), sign, room, ratio)
    }
}

#[cfg(test)]
mod tests {
    use kudari_core::fonts::Fonts;

    use super::*;

    fn fonts() -> WindowsFonts {
        WindowsFonts::new(&Choice {
            family: "Consolas".to_owned(),
            size: 16.0,
            emoji: String::new(),
            anti_alias: true,
        })
    }

    #[test]
    fn a_letter_has_pixels_over_its_baseline() {
        let fonts = fonts();
        let font = fonts.font(Face::Regular).unwrap();
        let glyph = fonts.glyph(&font, 'A').unwrap();
        let spot = Spot {
            place: (4.0, 20.0),
            pixel: (4, 20),
            ratio: 1.0,
        };
        let raster = fonts.raster(&font, glyph, spot);
        assert!(!raster.own_colors && raster.width > 4);
        assert!(raster.top < -8 && raster.top + (raster.pixels.len() as i32 / raster.width as i32) <= 1);
        // White, with the alpha multiplied in.
        assert!(raster.pixels.iter().all(|pixel| {
            let [alpha, red, green, blue] = pixel.to_be_bytes();
            alpha == red && red == green && green == blue
        }));
        // Twice the pixels at twice the scale.
        let large = fonts.raster(
            &font,
            glyph,
            Spot {
                pixel: (8, 40),
                ratio: 2.0,
                ..spot
            },
        );
        assert!(large.width > raster.width + 4);
    }

    #[test]
    fn an_emoji_has_colors_of_its_own_and_comes_from_one_font() {
        let mut fonts = Fonts::new(fonts());
        let mut seen = Vec::new();
        for text in ["\u{1f600}", "\u{1f601}"] {
            assert!(fonts.glyphs(Face::Regular, text, |placed| seen.push(placed)));
        }
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].font, seen[1].font, "one font for both");
        let font = fonts.font(seen[0].font).unwrap();
        let spot = Spot {
            place: (0.0, 16.0),
            pixel: (0, 16),
            ratio: 1.0,
        };
        assert!(fonts.source().raster(font, seen[0].glyph, spot).own_colors);
    }

    #[test]
    fn the_letters_of_a_text_stand_side_by_side() {
        let fonts = fonts();
        let spot = Spot {
            place: (4.0, 20.0),
            pixel: (4, 20),
            ratio: 1.0,
        };
        let width = |text| fonts.raster_text(Face::Regular, text, spot).width;
        assert!(width("mm") >= width("m") + 7, "{} {}", width("mm"), width("m"));
    }

    #[test]
    fn a_cell_holds_a_letter() {
        let choice = fonts().choice;
        let cell = choice.cell(0, 1.0);
        assert!((7.0..=10.0).contains(&cell.width), "{cell:?}");
        assert!((17.0..=21.0).contains(&cell.height), "{cell:?}");
        assert!(cell.ascent > 10.0 && cell.ascent < cell.height);
        assert!((choice.cell(3, 1.0).height - cell.height - 3.0).abs() < 0.01);
    }

    #[test]
    fn the_letters_of_a_badge_stay_in_its_room() {
        let fonts = fonts();
        let lettering = Lettering {
            family: String::new(),
            size: Size::Pixels(32),
            terminal_font: 1,
        };
        let (width, height) = fonts.size(&lettering, "badge");
        assert!(width > 60.0 && (30.0..50.0).contains(&height), "{width} {height}");
    }
}
