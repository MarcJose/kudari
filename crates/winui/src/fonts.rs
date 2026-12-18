// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of `DirectWrite` for [`kudari_core::fonts`].

use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Plate, Sign, Size};
use kudari_core::fonts::{Cell, Face, Measures, Piece, Source};
use kudari_core::settings::Settings;
use windows::Win32::Graphics::DirectWrite::IDWriteFontFace5;
use windows_numerics::Vector2;
use windows_text::{FontCollection, FontFace, FontStyle, FontWeight, GlyphImage, TextFormat, TextLayout, WordWrapping};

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
    fn images(&self, font: &Font, glyph: u32, (x, y): (f32, f32), ratio: f64) -> Vec<(GlyphImage, Option<[f32; 4]>)> {
        let size = font.size * ratio as f32;
        let draw = |glyph: u16| {
            let mut image = font.face.rasterize(glyph, size, Vector2::new(x, y))?;
            if !self.choice.anti_alias {
                for alpha in &mut image.data {
                    *alpha = if *alpha > 127 { 255 } else { 0 };
                }
            }
            Some(image)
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
        let layout = TextLayout::new(text, &self.format(face), WIDE, WIDE);
        let runs = layout.glyph_runs();
        let base = layout.line_metrics().first().map_or(0.0, |line| line.baseline);
        runs.into_iter()
            .map(|run| Piece {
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
            })
            .collect()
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
        joined(&self.images(font, glyph, pen, spot.ratio))
    }

    /// Only where a font lacks a glyph, and then Windows has none for it in any font: its box.
    fn raster_text(&self, face: Face, text: &str, spot: Spot) -> Raster {
        let mut images = Vec::new();
        for piece in self.shape(face, text) {
            for (glyph, (x, y)) in piece.glyphs {
                let x = (spot.place.0 + x) * spot.ratio - f64::from(spot.pixel.0);
                let y = (spot.place.1 + y) * spot.ratio - f64::from(spot.pixel.1);
                let pen = ((x - x.floor()) as f32, (y - y.floor()) as f32);
                for (mut image, color) in self.images(&piece.font, glyph, pen, spot.ratio) {
                    image.left += x.floor() as i32;
                    image.top += y.floor() as i32;
                    images.push((image, color));
                }
            }
        }
        joined(&images)
    }
}

/// Puts images one over the other. Where none has colors, the image is white.
fn joined(images: &[(GlyphImage, Option<[f32; 4]>)]) -> Raster {
    let edge = |of: fn(&GlyphImage) -> i32| images.iter().map(move |(image, _)| of(image));
    let (Some(left), Some(top), Some(right), Some(bottom)) = (
        edge(|image| image.left).min(),
        edge(|image| image.top).min(),
        edge(|image| image.left + image.width as i32).max(),
        edge(|image| image.top + image.height as i32).max(),
    ) else {
        return Raster::default();
    };
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    let mut canvas = Canvas::new(width, height);
    for (image, color) in images {
        canvas.add(image, (image.left - left, image.top - top), color.unwrap_or([1.0; 4]));
    }
    Raster {
        left,
        top,
        width: width as u32,
        pixels: canvas.pixels(),
        own_colors: images.iter().any(|(_, color)| color.is_some()),
    }
}

/// An image that is drawn without the graphics card: red, green, blue and alpha, with the alpha
/// multiplied in.
struct Canvas {
    width: usize,
    pixels: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            pixels: vec![[0.0; 4]; width * height],
        }
    }

    /// Draws with `color`, whose alpha is not multiplied in, where `cover` lies over a pixel.
    fn blend(&mut self, x: i32, y: i32, cover: f32, [red, green, blue, alpha]: [f32; 4]) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if x >= self.width {
            return;
        }
        if let Some(pixel) = self.pixels.get_mut(y * self.width + x) {
            let alpha = cover * alpha;
            for (channel, color) in pixel.iter_mut().zip([red, green, blue, 1.0]) {
                *channel = color * alpha + *channel * (1.0 - alpha);
            }
        }
    }

    fn add(&mut self, image: &GlyphImage, (left, top): (i32, i32), color: [f32; 4]) {
        for (y, line) in image.data.chunks_exact(image.width.max(1) as usize).enumerate() {
            for (x, cover) in line.iter().enumerate().filter(|(_, cover)| **cover > 0) {
                self.blend(left + x as i32, top + y as i32, f32::from(*cover) / 255.0, color);
            }
        }
    }

    /// As [`Raster`] has them.
    fn pixels(&self) -> Vec<u32> {
        let byte = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as u8;
        self.pixels
            .iter()
            .map(|[red, green, blue, alpha]| u32::from_be_bytes([byte(*alpha), byte(*red), byte(*green), byte(*blue)]))
            .collect()
    }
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
        let mut canvas = Canvas::new(room.width as usize, room.height as usize);
        let color = |alpha: u8| [sign.ink.r, sign.ink.g, sign.ink.b, alpha].map(|channel| f32::from(channel) / 255.0);
        if let Some(plate) = &sign.plate {
            for y in 0..room.height as i32 {
                for x in 0..room.width as i32 {
                    let middle = |at: i32, start: u32| f64::from(at) + f64::from(start) + 0.5;
                    let cover = cover(plate, (middle(x, room.left), middle(y, room.top)), ratio);
                    canvas.blend(x, y, cover, color(plate.alpha));
                }
            }
        }
        let layout = TextLayout::new(&sign.text, &self.badge(&sign.lettering), WIDE, WIDE);
        for run in layout.glyph_runs() {
            let font = Font {
                face: run.font_face,
                size: run.font_size,
            };
            for glyph in run.glyphs {
                let x = (sign.place.x + f64::from(glyph.position.x)) * ratio - f64::from(room.left);
                let y = (sign.place.y + f64::from(glyph.position.y)) * ratio - f64::from(room.top);
                let pen = ((x - x.floor()) as f32, (y - y.floor()) as f32);
                for (image, own) in self.images(&font, glyph.id.into(), pen, ratio) {
                    let corner = (x.floor() as i32 + image.left, y.floor() as i32 + image.top);
                    let mut ink = own.unwrap_or_else(|| color(255));
                    if let Some(alpha) = ink.last_mut() {
                        *alpha *= f32::from(sign.alpha) / 255.0;
                    }
                    canvas.add(&image, corner, ink);
                }
            }
        }
        canvas.pixels()
    }
}

/// How much of the pixel with its middle at `x`, `y` a plate with round corners covers.
fn cover(plate: &Plate, (x, y): (f64, f64), ratio: f64) -> f32 {
    let half = (plate.rect.width * ratio / 2.0, plate.rect.height * ratio / 2.0);
    let radius = (plate.radius * ratio).min(half.0).min(half.1);
    let from_middle = |at: f64, start: f64, half: f64| (at - start * ratio - half).abs() - (half - radius);
    let (right, down) = (
        from_middle(x, plate.rect.x, half.0),
        from_middle(y, plate.rect.y, half.1),
    );
    let outside = right.max(0.0).hypot(down.max(0.0)) + right.max(down).min(0.0) - radius;
    (0.5 - outside).clamp(0.0, 1.0) as f32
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
    fn a_plate_has_round_corners() {
        let plate = Plate {
            rect: kudari_core::render::Rect {
                x: 10.0,
                y: 10.0,
                width: 40.0,
                height: 20.0,
            },
            radius: 6.0,
            alpha: 255,
        };
        let at = |x, y| cover(&plate, (x, y), 1.0);
        assert!(at(30.5, 20.5) > 0.99, "the middle");
        assert!(at(30.5, 10.5) > 0.99, "an edge");
        assert!(at(10.5, 10.5) < 0.01, "a corner");
        assert!(at(9.5, 20.5) < 0.01, "outside");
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
