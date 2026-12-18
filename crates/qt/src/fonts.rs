// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of Qt for [`kudari_core::fonts`].

use cxx_qt_lib::{QFont, QPointF};
use kudari_core::atlas::{Raster, Spot};
use kudari_core::fonts::{Face, Measures, Piece, Source};

use crate::qt as kde;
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
