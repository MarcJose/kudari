// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of `cosmic-text`, which COSMIC draws its own texts with, for [`kudari_core::fonts`].

use std::cell::RefCell;
use std::sync::{Arc, PoisonError};

use cosmic::iced::advanced::graphics::text::cosmic_text::{
    self, Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FontSystem, Metrics, Shaping, Style, SubpixelBin, SwashCache,
    SwashContent, Weight, fontdb,
};
use cosmic::iced::advanced::graphics::text::font_system;
use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign, Size};
use kudari_core::fonts::{Cell, Face, Measures, Piece, Source};
use kudari_core::options::Options;
use kudari_core::paint;
use kudari_core::settings::Settings;

/// The size of the text of COSMIC, in pixels of the interface.
pub const USUAL: f32 = 14.0;
/// No text is smaller than 4 points.
const SMALLEST: f32 = 4.0 * POINT;
/// A point at the 96 dots an inch that a pixel of the interface stands for.
const POINT: f32 = 96.0 / 72.0;
/// The line of a text, as a part of its size.
const LINE: f32 = 1.2;

/// Does something with the fonts of the system, which the whole interface shares.
pub fn system<R>(action: impl FnOnce(&mut FontSystem) -> R) -> R {
    let mut system = font_system().write().unwrap_or_else(PoisonError::into_inner);
    action(system.raw())
}

/// What the fonts of a terminal are made from; others need others.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub family: String,
    /// In pixels of the interface.
    pub size: f32,
    emoji: String,
    anti_alias: bool,
}

impl Choice {
    /// The fonts of the settings, `zoom` points larger, with `usual` as the font for terminals of
    /// the desktop.
    pub fn new(settings: &Settings, options: &Options, zoom: i32, usual: &str) -> Self {
        let size = if settings.font_size > 0 {
            settings.font_size as f32 * POINT
        } else {
            USUAL
        };
        Self {
            family: family(&[&settings.font_family, usual]),
            size: (size + zoom as f32 * POINT).max(SMALLEST),
            emoji: emoji(&options.emoji_font),
            anti_alias: options.anti_alias,
        }
    }

    /// The size of a cell at `ratio` pixels of the screen for each of the interface.
    pub fn cell(&self, spacing: i32, ratio: f64) -> Cell {
        Cell::new(measures(&self.family, self.size), spacing.into(), ratio)
    }

    /// How wide and high a text in this font is.
    pub fn text_size(&self, text: &str) -> (f64, f64) {
        let wide = lay_out(attrs(&self.family, Face::Regular), self.size, text, |buffer| {
            buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max)
        });
        (wide.into(), (self.size * LINE).into())
    }
}

fn installed(fonts: &fontdb::Database, name: &str) -> bool {
    let mut faces = fonts.faces();
    !name.is_empty() && faces.any(|face| face.families.iter().any(|(family, _)| family == name))
}

/// The font for emoji: that of the settings, else the usual one with colors. For some of them,
/// `cosmic-text` would rather take a font for text that has them in black and white.
fn emoji(wanted: &str) -> String {
    const USUAL: &str = "Noto Color Emoji";
    if wanted.is_empty() && system(|system| installed(system.db(), USUAL)) {
        USUAL.to_owned()
    } else {
        wanted.to_owned()
    }
}

/// The first of `wanted` that is installed, else any font with a fixed width.
fn family(wanted: &[&str]) -> String {
    system(|system| {
        let usual = system.db().family_name(&Family::Monospace).to_owned();
        for name in wanted.iter().copied().chain([usual.as_str()]) {
            if installed(system.db(), name) {
                return name.to_owned();
            }
        }
        any_fixed(system).unwrap_or(usual)
    })
}

/// The fonts for text with a fixed width.
pub fn fixed() -> Vec<String> {
    system(|system| {
        let mut fixed = fixed_faces(system);
        fixed.dedup_by(|(second, _), (first, _)| first == second);
        fixed.retain(|(_, id)| has_letters(system, *id));
        fixed.into_iter().map(|(name, _)| name).collect()
    })
}

/// The first font for text with a fixed width, by its name: the order of the fonts is that of the
/// files on the disk, which differs between computers.
fn any_fixed(system: &mut FontSystem) -> Option<String> {
    let mut fixed = fixed_faces(system).into_iter();
    fixed.find(|(_, id)| has_letters(system, *id)).map(|(name, _)| name)
}

/// All faces with a fixed width, by the names of their fonts.
fn fixed_faces(system: &FontSystem) -> Vec<(String, fontdb::ID)> {
    let fixed = system.db().faces().filter(|face| face.monospaced);
    let mut fixed: Vec<_> = fixed
        .filter_map(|face| Some((face.families.first()?.0.clone(), face.id)))
        .collect();
    fixed.sort();
    fixed
}

/// Whether a font is one for text. Those for emoji have a fixed width as well.
fn has_letters(system: &mut FontSystem, id: fontdb::ID) -> bool {
    let font = system.get_font(id, Weight::NORMAL);
    font.is_some_and(|font| font.as_swash().charmap().map('M') != 0)
}

pub fn attrs(family: &str, face: Face) -> Attrs<'_> {
    let (bold, italic) = (
        matches!(face, Face::Bold | Face::BoldItalic),
        matches!(face, Face::Italic | Face::BoldItalic),
    );
    Attrs::new()
        .family(Family::Name(family))
        .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
        .style(if italic { Style::Italic } else { Style::Normal })
}

/// Lays a text out on one line, for `read`.
fn lay_out<R>(attrs: Attrs, size: f32, text: &str, read: impl FnOnce(&Buffer) -> R) -> R {
    system(|system| {
        let mut buffer = Buffer::new(system, Metrics::new(size, size * LINE));
        buffer.set_size(None, None);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(system, false);
        read(&buffer)
    })
}

/// The fonts of a text laid out on one line, each with its glyphs.
fn pieces(attrs: Attrs, size: f32, text: &str) -> Vec<Piece<Font>> {
    lay_out(attrs, size, text, |buffer| {
        let mut pieces: Vec<Piece<Font>> = Vec::new();
        for glyph in buffer.layout_runs().flat_map(|run| run.glyphs) {
            let font = Font {
                id: glyph.font_id,
                weight: glyph.font_weight,
                size: glyph.font_size,
                flags: glyph.cache_key_flags,
            };
            let place = (
                f64::from(glyph.x + glyph.font_size * glyph.x_offset),
                f64::from(glyph.y - glyph.font_size * glyph.y_offset),
            );
            let glyph = (glyph.glyph_id.into(), place);
            match pieces.last_mut() {
                Some(piece) if piece.font == font => piece.glyphs.push(glyph),
                _ => pieces.push(Piece {
                    font,
                    glyphs: vec![glyph],
                }),
            }
        }
        pieces
    })
}

/// The font that the first character of a text takes.
fn font(attrs: Attrs, size: f32, text: &str) -> Option<Font> {
    pieces(attrs, size, text).into_iter().next().map(|piece| piece.font)
}

fn measures(family: &str, size: f32) -> Measures {
    let loaded = font(attrs(family, Face::Regular), size, "M").and_then(|font| font.load());
    let Some(loaded) = loaded else {
        let size = f64::from(size);
        return Measures {
            advance: size * 0.6,
            height: size * 1.2,
            ascent: size,
        };
    };
    let font = loaded.as_swash();
    let metrics = font.metrics(&[]).scale(size);
    Measures {
        advance: font
            .glyph_metrics(&[])
            .scale(size)
            .advance_width(font.charmap().map('M'))
            .into(),
        height: (metrics.ascent + metrics.descent).into(),
        ascent: metrics.ascent.into(),
    }
}

/// A font in the size that it has in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    id: fontdb::ID,
    weight: Weight,
    size: f32,
    flags: CacheKeyFlags,
}

impl Font {
    fn load(&self) -> Option<Arc<cosmic_text::Font>> {
        system(|system| system.get_font(self.id, self.weight))
    }
}

/// The fonts of a terminal.
pub struct CosmicFonts {
    choice: Choice,
    images: RefCell<SwashCache>,
}

impl CosmicFonts {
    pub fn new(choice: &Choice) -> Self {
        Self {
            choice: choice.clone(),
            images: RefCell::new(SwashCache::new()),
        }
    }

    fn attrs(&self, face: Face) -> Attrs<'_> {
        let family = if face == Face::Emoji {
            &self.choice.emoji
        } else {
            &self.choice.family
        };
        attrs(family, face)
    }

    /// The font of a badge and its size.
    fn badge<'a>(&'a self, lettering: &'a Lettering) -> (Attrs<'a>, f32) {
        let family = if lettering.family.is_empty() {
            &self.choice.family
        } else {
            &lettering.family
        };
        let size = match lettering.size {
            Size::Points(points) => points as f32 * POINT,
            Size::Pixels(size) => size as f32,
        };
        (attrs(family, Face::Regular), size.max(1.0))
    }
}

impl Source for CosmicFonts {
    type Font = Font;

    fn font(&self, face: Face) -> Option<Font> {
        match face {
            Face::Emoji if self.choice.emoji.is_empty() => None,
            Face::Emoji => font(self.attrs(face), self.choice.size, "\u{1f600}"),
            _ => font(self.attrs(face), self.choice.size, "M"),
        }
    }

    fn glyph(&self, font: &Font, character: char) -> Option<u32> {
        let glyph = font.load()?.as_swash().charmap().map(character);
        (glyph != 0).then(|| glyph.into())
    }

    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Font>> {
        pieces(self.attrs(face), self.choice.size, text)
    }

    fn same(&self, one: &Font, other: &Font) -> bool {
        one == other
    }

    /// COSMIC mixes its texts as they are, without a correction.
    fn corrects(&self, _: &Font, _: f64) -> bool {
        false
    }

    fn raster(&self, font: &Font, glyph: u32, spot: Spot) -> Raster {
        let Ok(glyph_id) = u16::try_from(glyph) else {
            return Raster::default();
        };
        // Where the pen stands within its pixel, in quarters.
        let part = |place: f64, pixel: i32| match ((place * spot.ratio - f64::from(pixel)) * 4.0).round() as i32 {
            i32::MIN..=0 => SubpixelBin::Zero,
            1 => SubpixelBin::One,
            2 => SubpixelBin::Two,
            _ => SubpixelBin::Three,
        };
        let key = CacheKey {
            font_id: font.id,
            glyph_id,
            font_size_bits: (font.size * spot.ratio as f32).to_bits(),
            x_bin: part(spot.place.0, spot.pixel.0),
            y_bin: part(spot.place.1, spot.pixel.1),
            font_weight: font.weight,
            flags: font.flags,
        };
        // The atlas of the core keeps the images.
        let image = system(|system| self.images.borrow_mut().get_image_uncached(system, key));
        let Some(image) = image else {
            return Raster::default();
        };
        let own_colors = image.content == SwashContent::Color;
        let pixels = if own_colors {
            image.data.as_chunks().0.iter().copied().map(colored).collect()
        } else {
            let cover = |alpha: u8| match alpha {
                _ if self.choice.anti_alias => alpha,
                128.. => 255,
                _ => 0,
            };
            let white = |alpha: &u8| u32::from_ne_bytes([cover(*alpha); 4]);
            image.data.iter().map(white).collect()
        };
        Raster {
            left: image.placement.left,
            top: -image.placement.top,
            width: image.placement.width,
            pixels,
            own_colors,
        }
    }
}

/// A pixel of an image with colors, with its alpha multiplied in.
fn colored([red, green, blue, alpha]: [u8; 4]) -> u32 {
    let part = |channel: u8| (u16::from(channel) * u16::from(alpha) / 255) as u8;
    u32::from_be_bytes([alpha, part(red), part(green), part(blue)])
}

impl Letters for CosmicFonts {
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
        let (attrs, size) = self.badge(lettering);
        let wide = lay_out(attrs, size, text, |buffer| {
            buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max)
        });
        (wide.into(), (size * LINE).into())
    }

    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
        let (attrs, size) = self.badge(&sign.lettering);
        let ascent = lay_out(attrs.clone(), size, &sign.text, |buffer| {
            buffer.layout_runs().next().map_or(size, |run| run.line_y)
        });
        paint::sign(self, &pieces(attrs, size, &sign.text), ascent.into(), sign, room, ratio)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the fonts of the system, whichever it has.
    fn fonts() -> CosmicFonts {
        CosmicFonts::new(&Choice {
            family: family(&["No such font"]),
            size: 16.0,
            emoji: emoji(""),
            anti_alias: true,
        })
    }

    const SPOT: Spot = Spot {
        place: (4.0, 20.0),
        pixel: (4, 20),
        ratio: 1.0,
    };

    #[test]
    fn every_fixed_font_is_offered_once_by_its_name() {
        let names = fixed();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
        assert_eq!(names.first(), system(any_fixed).as_ref());
        // Those for emoji are no choice for text.
        assert!(!names.iter().any(|name| name.contains("Emoji")), "{names:?}");
    }

    #[test]
    fn a_letter_has_pixels_over_its_baseline() {
        let fonts = fonts();
        let font = fonts.font(Face::Regular).unwrap();
        let glyph = fonts.glyph(&font, 'A').unwrap();
        let raster = fonts.raster(&font, glyph, SPOT);
        assert!(!raster.own_colors && raster.width > 4);
        let high = raster.pixels.len() as i32 / raster.width as i32;
        assert!(raster.top < -8 && raster.top + high <= 1, "{} {high}", raster.top);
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
                ..SPOT
            },
        );
        assert!(large.width > raster.width + 4);
        assert_eq!(fonts.glyph(&font, '\u{f0000}'), None, "one that no font has");
    }

    #[test]
    fn smoothing_can_be_off() {
        let mut fonts = fonts();
        fonts.choice.anti_alias = false;
        let font = fonts.font(Face::Regular).unwrap();
        let raster = fonts.raster(&font, fonts.glyph(&font, 'S').unwrap(), SPOT);
        assert!(raster.pixels.contains(&u32::MAX));
        assert!(raster.pixels.iter().all(|pixel| [0, u32::MAX].contains(pixel)));
    }

    #[test]
    fn a_cell_holds_a_letter() {
        let choice = fonts().choice;
        let cell = choice.cell(0, 1.0);
        assert!((7.0..=11.0).contains(&cell.width), "{cell:?}");
        assert!((16.0..=24.0).contains(&cell.height), "{cell:?}");
        assert!(cell.ascent > 10.0 && cell.ascent < cell.height);
        assert!((choice.cell(3, 1.0).height - cell.height - 3.0).abs() < 0.01);
        let (one, two) = (choice.text_size("m").0, choice.text_size("mm").0);
        assert!((two - 2.0 * one).abs() < 0.01 && one > 6.0, "{one} {two}");
    }

    #[test]
    fn colors_have_their_alpha_multiplied_in() {
        assert_eq!(colored([255, 128, 0, 255]), 0xffff_8000);
        assert_eq!(colored([255, 255, 0, 51]), 0x3333_3300);
    }

    #[test]
    fn the_font_for_emoji_is_that_of_the_settings() {
        assert_eq!(emoji("Mine"), "Mine");
        let fonts = fonts();
        if fonts.choice.emoji.is_empty() {
            assert!(fonts.font(Face::Emoji).is_none());
            return;
        }
        let font = fonts.font(Face::Emoji).unwrap();
        for character in ['\u{1f600}', '\u{1f389}'] {
            let glyph = fonts.glyph(&font, character).unwrap();
            assert!(fonts.raster(&font, glyph, SPOT).own_colors, "{character}");
        }
    }

    #[test]
    fn a_font_for_emoji_is_none_for_text() {
        let letters_of = |name: &str| {
            system(|system| {
                let is_it = |face: &&fontdb::FaceInfo| face.families.iter().any(|(family, _)| family == name);
                let id = system.db().faces().find(is_it).map(|face| face.id)?;
                Some(has_letters(system, id))
            })
        };
        let any = system(any_fixed).unwrap();
        assert_eq!(letters_of(&any), Some(true), "{any}");
        assert_ne!(letters_of("Noto Color Emoji"), Some(true));
    }
}
