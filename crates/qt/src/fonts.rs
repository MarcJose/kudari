// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of Qt for [`kudari_core::fonts`].

use std::pin::Pin;

use alacritty_terminal::vte::ansi::Rgb;
use cxx_qt_lib::{QFont, QPainter, QPointF};
use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign, Size};
use kudari_core::colors::parse_color;
use kudari_core::fonts::{Face, Measures, Piece, Source};
use kudari_core::render::Rect;

use crate::qt as kde;
use crate::quads;
use crate::terminal;

/// What the fonts of a terminal are made from; others need others.
#[derive(Clone, PartialEq)]
pub struct Choice {
    font: QFont,
    anti_alias: bool,
    hinting: bool,
    emoji_font: String,
    /// The dots per inch of what they draw on, from `kde::rk_painter_dpi`.
    dpi: i32,
}

impl Choice {
    pub fn new(font: &QFont, view: &terminal::Options, dpi: i32) -> Self {
        Self {
            font: font.clone(),
            anti_alias: view.anti_alias,
            hinting: view.hinting,
            emoji_font: view.emoji_font.clone(),
            dpi,
        }
    }
}

/// The fonts of a terminal. Their raw fonts belong to the thread that made them.
pub struct QtFonts {
    regular: QFont,
    bold: QFont,
    italic: QFont,
    bold_italic: QFont,
    emoji: Option<QFont>,
    /// As the user chose it, for the badge.
    chosen: QFont,
    dpi: i32,
}

impl QtFonts {
    pub fn new(choice: &Choice) -> Self {
        let variant = |bold: bool, italic: bool| {
            let mut font = choice.font.clone();
            kde::rk_font_rendering(&mut font, choice.anti_alias, choice.hinting);
            font.set_bold(bold);
            font.set_italic(italic);
            font
        };
        let emoji = (!choice.emoji_font.is_empty()).then(|| {
            let mut font = variant(false, false);
            kde::rk_font_family(&mut font, &kde::qs(&choice.emoji_font));
            font
        });
        Self {
            regular: variant(false, false),
            bold: variant(true, false),
            italic: variant(false, true),
            bold_italic: variant(true, true),
            emoji,
            chosen: choice.font.clone(),
            dpi: choice.dpi,
        }
    }

    /// The font of `face` for a painter, which draws the texts that have no glyphs.
    pub fn of(&self, face: Face) -> &QFont {
        match face {
            Face::Regular => &self.regular,
            Face::Bold => &self.bold,
            Face::Italic => &self.italic,
            Face::BoldItalic => &self.bold_italic,
            Face::Emoji => self.emoji.as_ref().unwrap_or(&self.regular),
        }
    }
}

impl Source for QtFonts {
    type Font = cxx::UniquePtr<kde::QRawFont>;

    fn font(&self, face: Face) -> Option<Self::Font> {
        if face == Face::Emoji && self.emoji.is_none() {
            return None;
        }
        Some(kde::rk_raw_font(self.of(face), self.dpi)).filter(|font| !font.is_null())
    }

    fn glyph(&self, font: &Self::Font, character: char) -> Option<u32> {
        Some(kde::rk_glyph_index(font.as_ref()?, character.into())).filter(|glyph| *glyph != 0)
    }

    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Self::Font>> {
        let shaped = kde::rk_shape(self.of(face), self.dpi, &kde::qs(text));
        let Some(shaped) = shaped.as_ref() else {
            return Vec::new();
        };
        (0..kde::rk_shaped_runs(shaped))
            .map(|run| {
                let places = kde::rk_shaped_places(shaped, run);
                let places = places.as_chunks::<2>().0.iter().map(|&[x, y]| (x, y));
                Piece {
                    font: kde::rk_shaped_font(shaped, run),
                    glyphs: kde::rk_shaped_glyphs(shaped, run).into_iter().zip(places).collect(),
                }
            })
            .collect()
    }

    fn same(&self, one: &Self::Font, other: &Self::Font) -> bool {
        match (one.as_ref(), other.as_ref()) {
            (Some(one), Some(other)) => kde::rk_same_raw_font(one, other),
            _ => false,
        }
    }

    fn corrects(&self, font: &Self::Font, ratio: f64) -> bool {
        font.as_ref().is_some_and(|font| kde::rk_corrects_text(font, ratio))
    }

    fn raster(&self, font: &Self::Font, glyph: u32, spot: Spot) -> Raster {
        font.as_ref().map_or_else(Raster::default, |font| {
            let (x, y) = spot.pixel;
            drawn(kde::rk_raster_glyph(font, glyph, &point(spot.place), x, y, spot.ratio))
        })
    }

    fn raster_text(&self, face: Face, text: &str, spot: Spot) -> Raster {
        let (x, y) = spot.pixel;
        let (font, text, place) = (self.of(face), kde::qs(text), point(spot.place));
        drawn(kde::rk_raster_text(font, &text, &place, x, y, spot.ratio))
    }
}

impl QtFonts {
    fn badge(&self, lettering: &Lettering) -> QFont {
        let (points, pixels) = match lettering.size {
            Size::Points(points) => (points, 0),
            Size::Pixels(pixels) => (0, pixels),
        };
        kde::rk_badge_font(&self.chosen, &kde::qs(&lettering.family), points, pixels)
    }

    /// Draws a badge into a painted frame.
    pub fn draw_badge(&self, painter: Pin<&mut QPainter>, sign: &Sign) {
        kde::rk_draw_badge(
            painter,
            &self.badge(&sign.lettering),
            &kde::qs(&sign.text),
            &shown(sign),
        );
    }
}

impl Letters for QtFonts {
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
        let size = kde::rk_badge_size(&self.badge(lettering), &kde::qs(text));
        (size.width(), size.height())
    }

    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
        let (font, text) = (self.badge(&sign.lettering), kde::qs(&sign.text));
        kde::rk_raster_badge(&font, &text, &shown(sign), &quads::area(room), ratio)
    }

    fn color(&self, text: &str) -> Option<Rgb> {
        parse_color(&kde::rk_color_from_text(&kde::qs(text)).to_string())
    }
}

fn shown(sign: &Sign) -> kde::RkSign {
    let sides = |rect: &Rect| [rect.x, rect.y, rect.width, rect.height];
    let color = |alpha: u8| u32::from_be_bytes([alpha, sign.ink.r, sign.ink.g, sign.ink.b]);
    let plate = sign.plate.as_ref();
    kde::RkSign {
        place: sides(&sign.place),
        ink: color(sign.alpha),
        plate: plate.map_or([0.0; 4], |plate| sides(&plate.rect)),
        radius: plate.map_or(0.0, |plate| plate.radius),
        plate_color: plate.map_or(0, |plate| color(plate.alpha)),
    }
}

fn point((x, y): (f64, f64)) -> QPointF {
    QPointF::new(x, y)
}

fn drawn(raster: kde::RkRaster) -> Raster {
    Raster {
        left: raster.left,
        top: raster.top,
        width: raster.width.max(0) as u32,
        pixels: raster.pixels,
        own_colors: raster.own_colors,
    }
}

/// The measures of a font on the screen, for the size of a cell.
pub fn measures(font: &QFont) -> Measures {
    let [advance, height, ascent] = kde::rk_font_measures(font);
    Measures {
        advance,
        height,
        ascent,
    }
}
