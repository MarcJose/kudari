// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of the terminals, with Core Text as for all texts of macOS.

use std::ptr::NonNull;

use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign, Size};
use kudari_core::fonts::{Cell, Face, Measures, Piece, Source};
use kudari_core::options::Options;
use kudari_core::paint;
use kudari_core::settings::Settings;
use objc2::rc::Retained;
use objc2_app_kit::{NSFont, NSFontWeightRegular};
use objc2_core_foundation::{
    CFArray, CFAttributedString, CFDictionary, CFRange, CFRetained, CFString, CGFloat, CGPoint, CGSize,
};
use objc2_core_graphics::{CGColor, CGContext};
use objc2_core_text::{
    CTFont, CTFontOrientation, CTFontSymbolicTraits, CTLine, CTRun, CTTypesetter, kCTFontAttributeName,
};

use crate::bitmap::Bitmap;

/// The smallest size of a text, in points.
const SMALLEST: f64 = 4.0;
/// The size of the texts of terminals where macOS tells none, in points.
const DEFAULT_SIZE: f64 = 12.0;

/// A font as Core Text has it.
#[derive(Clone)]
pub struct Font(pub CFRetained<CTFont>);

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }
}

/// What the fonts of a terminal are made from.
#[derive(Clone, PartialEq)]
pub struct Choice {
    font: Font,
    /// That for emoji, or empty for the one of macOS.
    emoji: String,
    smooth: bool,
}

impl Choice {
    /// The fonts of the settings, or the monospaced one of macOS where they name none, `zoom` points
    /// larger.
    pub fn new(settings: &Settings, options: &Options, zoom: i32) -> Self {
        let size = if settings.font_size > 0 {
            f64::from(settings.font_size)
        } else {
            default_size()
        };
        let size = (size + f64::from(zoom)).max(SMALLEST);
        Self {
            font: Font(font(&settings.font_family, size)),
            emoji: options.emoji_font.clone(),
            smooth: options.anti_alias,
        }
    }

    fn font(&self, face: Face) -> Option<Font> {
        let regular = &self.font.0;
        let traits = match face {
            Face::Regular => return Some(self.font.clone()),
            Face::Emoji if self.emoji.is_empty() => return None,
            Face::Emoji => {
                // SAFETY: a name and a size; no matrix.
                let emoji =
                    unsafe { CTFont::with_name(&CFString::from_str(&self.emoji), regular.size(), std::ptr::null()) };
                return Some(Font(emoji));
            }
            Face::Bold => CTFontSymbolicTraits::BoldTrait,
            Face::Italic => CTFontSymbolicTraits::ItalicTrait,
            Face::BoldItalic => CTFontSymbolicTraits::BoldTrait | CTFontSymbolicTraits::ItalicTrait,
        };
        // SAFETY: the size of the font, no matrix, and the traits it asks for.
        let styled = unsafe { regular.copy_with_symbolic_traits(0.0, std::ptr::null(), traits, traits) };
        // A font without that style draws in its regular one.
        Some(Font(styled.unwrap_or_else(|| regular.clone())))
    }

    /// The size of a cell at `ratio` pixels of the screen for each of the interface.
    pub fn cell(&self, spacing: i32, ratio: f64) -> Cell {
        let font = &self.font.0;
        let advance = glyph(font, 'M').map_or(0.0, |glyph| advance(font, glyph));
        // SAFETY: plain measures of a font.
        let (ascent, descent) = unsafe { (font.ascent(), font.descent()) };
        let measures = Measures {
            advance,
            height: ascent + descent,
            ascent,
        };
        Cell::new(measures, spacing.into(), ratio)
    }

    /// How wide and high a text in this font is.
    pub fn text_size(&self, text: &str) -> (f64, f64) {
        size(&self.font.0, text)
    }
}

/// The size of the monospaced font that the user chose for macOS, or a default one.
fn default_size() -> f64 {
    NSFont::userFixedPitchFontOfSize(0.0).map_or(DEFAULT_SIZE, |font| font.pointSize())
}

/// The font `family` in `size` points, or the monospaced one of macOS where it names none.
fn font(family: &str, size: CGFloat) -> CFRetained<CTFont> {
    if family.is_empty() {
        // SAFETY: a size and a weight that AppKit gives.
        let system = NSFont::monospacedSystemFontOfSize_weight(size, unsafe { NSFontWeightRegular });
        return core_text(system);
    }
    // SAFETY: a name and a size; no matrix. Core Text takes another font for a name it lacks.
    unsafe { CTFont::with_name(&CFString::from_str(family), size, std::ptr::null()) }
}

/// The font of Core Text that a font of AppKit is: the one stands for the other.
fn core_text(font: Retained<NSFont>) -> CFRetained<CTFont> {
    let raw = Retained::into_raw(font).cast::<CTFont>();
    // SAFETY: an `NSFont` is a `CTFont`, and the reference that the `Retained` held goes over.
    unsafe { CFRetained::from_raw(NonNull::new_unchecked(raw)) }
}

/// The glyph of `character` in `font` itself, if it has one.
fn glyph(font: &CTFont, character: char) -> Option<u16> {
    let mut units = [0_u16; 2];
    let count = character.encode_utf16(&mut units).len();
    let mut glyphs = [0_u16; 2];
    // SAFETY: as many characters and glyphs as `count`, which is at most 2.
    let found = unsafe {
        font.glyphs_for_characters(
            NonNull::from(&mut units).cast(),
            NonNull::from(&mut glyphs).cast(),
            count as isize,
        )
    };
    let [glyph, ..] = glyphs;
    (found && glyph != 0).then_some(glyph)
}

/// How far `glyph` of `font` moves the pen.
fn advance(font: &CTFont, glyph: u16) -> f64 {
    let mut glyph = glyph;
    let mut advance = CGSize::ZERO;
    // SAFETY: one glyph and room for its advance.
    unsafe {
        font.advances_for_glyphs(
            CTFontOrientation::Horizontal,
            NonNull::from(&mut glyph),
            &raw mut advance,
            1,
        );
    }
    advance.width
}

/// The monospaced font of macOS in `size` points, for the texts on paper.
pub fn fixed(size: f64) -> Font {
    Font(font("", size))
}

/// Writes `text` on one line with its baseline at `y`, on a context whose lines go up.
pub fn write(context: &CGContext, font: &Font, text: &str, x: f64, y: f64) {
    if let Some(line) = line(&font.0, text) {
        CGContext::set_text_position(Some(context), x, y);
        // SAFETY: both live until it returns.
        unsafe { line.draw(context) };
    }
}

/// The lengths of the lines that `text` takes where they are `width` wide, at least one.
pub fn broken(font: &Font, text: &str, width: f64) -> Vec<usize> {
    let columns = glyph(&font.0, 'M').map_or(0.0, |glyph| width / advance(&font.0, glyph));
    // Nearly all lines of a terminal: they need no look at each character.
    if text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) && text.len() as f64 <= columns {
        return vec![text.len()];
    }
    let Some(attributed) = attributed(&font.0, text) else {
        return vec![text.len()];
    };
    // SAFETY: a text with its font.
    let typesetter = unsafe { CTTypesetter::with_attributed_string(&attributed) };
    let mut lengths = Vec::new();
    let (mut rest, mut from) = (text, 0);
    while !rest.is_empty() {
        // SAFETY: a place within the text.
        let units = unsafe { typesetter.suggest_cluster_break(from, width) };
        let mut taken = 0;
        let mut length = 0;
        // Core Text counts in UTF-16. At least one character goes on, so that it ends.
        for character in rest.chars() {
            if length > 0 && taken >= units {
                break;
            }
            taken += character.len_utf16() as isize;
            length += character.len_utf8();
        }
        lengths.push(length);
        from += taken;
        rest = rest.get(length..).unwrap_or_default();
    }
    lengths
}

/// A line of `text` in `font`, with the fonts that macOS takes for what that font lacks.
fn line(font: &CTFont, text: &str) -> Option<CFRetained<CTLine>> {
    // SAFETY: a text with its font.
    attributed(font, text).map(|text| unsafe { CTLine::with_attributed_string(&text) })
}

fn attributed(font: &CTFont, text: &str) -> Option<CFRetained<CFAttributedString>> {
    if text.is_empty() {
        return None;
    }
    // SAFETY: a name that Core Text gives.
    let key = unsafe { kCTFontAttributeName };
    let attributes = CFDictionary::<CFString, CTFont>::from_slices(&[key], &[font]);
    // SAFETY: a text and its attributes, which name a font.
    unsafe { CFAttributedString::new(None, Some(&CFString::from_str(text)), Some(attributes.as_opaque())) }
}

/// How wide and high `text` is in `font`.
pub fn size(font: &CTFont, text: &str) -> (f64, f64) {
    // SAFETY: plain measures of a font.
    let height = unsafe { font.ascent() + font.descent() };
    let Some(line) = line(font, text) else {
        return (0.0, height);
    };
    // SAFETY: the measures that are not needed are not asked for.
    let width = unsafe { line.typographic_bounds(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    (width, height)
}

/// The fonts of `text` laid out on one line in `font`, each with its glyphs.
fn pieces(font: &CTFont, text: &str) -> Vec<Piece<Font>> {
    let Some(line) = line(font, text) else {
        return Vec::new();
    };
    // SAFETY: the runs of a line are runs.
    let runs = unsafe { line.glyph_runs() };
    // SAFETY: as above.
    let runs: &CFArray<CTRun> = unsafe { runs.cast_unchecked() };
    runs.iter().filter_map(|run| piece(&run)).collect()
}

/// The glyphs of one run, in its font.
fn piece(run: &CTRun) -> Option<Piece<Font>> {
    // SAFETY: plain questions to a run.
    let count = usize::try_from(unsafe { run.glyph_count() })
        .ok()
        .filter(|count| *count > 0)?;
    let mut glyphs = vec![0_u16; count];
    let mut places = vec![CGPoint::ZERO; count];
    let all = CFRange { location: 0, length: 0 };
    // SAFETY: room for all glyphs of the run and their places.
    unsafe {
        run.glyphs(all, NonNull::new(glyphs.as_mut_ptr())?);
        run.positions(all, NonNull::new(places.as_mut_ptr())?);
    }
    // SAFETY: as above; the attributes of a run name its font.
    let attributes = unsafe { run.attributes() };
    // SAFETY: as above.
    let attributes: &CFDictionary<CFString, CTFont> = unsafe { attributes.cast_unchecked() };
    // SAFETY: a name that Core Text gives.
    let font = attributes.get(unsafe { kCTFontAttributeName })?;
    // Core Text counts up from the baseline, Kudari down.
    let glyphs = glyphs
        .into_iter()
        .zip(places)
        .map(|(glyph, place)| (u32::from(glyph), (place.x, -place.y)))
        .collect();
    Some(Piece {
        font: Font(font),
        glyphs,
    })
}

/// Draws `glyphs` of `font` at `places` in `color`, on a context whose lines go down.
pub fn draw(context: &CGContext, font: &CTFont, glyphs: &[u16], places: &[[f64; 2]], color: &CGColor, smooth: bool) {
    let count = glyphs.len().min(places.len());
    let Some(glyphs) = glyphs.get(..count).filter(|glyphs| !glyphs.is_empty()) else {
        return;
    };
    // Core Text draws upright where the lines go up.
    let places: Vec<CGPoint> = places.iter().take(count).map(|[x, y]| CGPoint::new(*x, -*y)).collect();
    let pen = Some(context);
    CGContext::save_g_state(pen);
    CGContext::scale_ctm(pen, 1.0, -1.0);
    CGContext::set_should_antialias(pen, smooth);
    CGContext::set_fill_color_with_color(pen, Some(color));
    // SAFETY: as many glyphs as places, which live until it returns.
    unsafe {
        font.draw_glyphs(
            NonNull::from(glyphs).cast(),
            NonNull::from(places.as_slice()).cast(),
            count,
            context,
        );
    }
    CGContext::restore_g_state(pen);
}

/// The fonts of a terminal.
pub struct MacFonts {
    choice: Choice,
}

impl MacFonts {
    pub fn new(choice: &Choice) -> Self {
        Self { choice: choice.clone() }
    }

    /// Whether the texts have smooth edges.
    pub fn smooth(&self) -> bool {
        self.choice.smooth
    }

    /// The font of a badge.
    fn badge(&self, lettering: &Lettering) -> CFRetained<CTFont> {
        let size = match lettering.size {
            // A point is a pixel of the interface on macOS.
            Size::Points(size) | Size::Pixels(size) => f64::from(size.max(1)),
        };
        if lettering.family.is_empty() {
            // SAFETY: the font of the terminal at another size, without a matrix.
            let font = unsafe { self.choice.font.0.copy_with_attributes(size, std::ptr::null(), None) };
            return font;
        }
        font(&lettering.family, size)
    }
}

impl Source for MacFonts {
    type Font = Font;

    fn font(&self, face: Face) -> Option<Font> {
        self.choice.font(face)
    }

    fn glyph(&self, font: &Font, character: char) -> Option<u32> {
        glyph(&font.0, character).map(u32::from)
    }

    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Font>> {
        let Some(font) = self.choice.font(face) else {
            return Vec::new();
        };
        pieces(&font.0, text)
    }

    fn same(&self, one: &Font, other: &Font) -> bool {
        one == other
    }

    /// macOS mixes its texts as they are, without a correction.
    fn corrects(&self, _: &Font, _: f64) -> bool {
        false
    }

    fn raster(&self, font: &Font, glyph: u32, spot: Spot) -> Raster {
        u16::try_from(glyph)
            .ok()
            .and_then(|glyph| raster(&font.0, glyph, spot, self.choice.smooth))
            .unwrap_or_default()
    }
}

/// Draws a glyph as an image, white on nothing, for the badge.
fn raster(font: &CTFont, glyph: u16, spot: Spot, smooth: bool) -> Option<Raster> {
    let mut one = glyph;
    // SAFETY: one glyph; its own rectangle is not asked for.
    let ink = unsafe {
        font.bounding_rects_for_glyphs(
            CTFontOrientation::Horizontal,
            NonNull::from(&mut one),
            std::ptr::null_mut(),
            1,
        )
    };
    if ink.size.width <= 0.0 || ink.size.height <= 0.0 {
        return None;
    }
    let ratio = spot.ratio;
    // Where the point stands within its pixel.
    let within = |place: f64, pixel: i32| place * ratio - f64::from(pixel);
    let (x, y) = (within(spot.place.0, spot.pixel.0), within(spot.place.1, spot.pixel.1));
    // A pixel more on each side, for its smooth edges. Core Text counts up from the baseline.
    let left = (x + ink.origin.x * ratio).floor() - 1.0;
    let right = (x + (ink.origin.x + ink.size.width) * ratio).ceil() + 1.0;
    let top = (y - (ink.origin.y + ink.size.height) * ratio).floor() - 1.0;
    let bottom = (y - ink.origin.y * ratio).ceil() + 1.0;
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    let bitmap = Bitmap::new(width, height)?;
    bitmap.flip();
    let context = bitmap.context();
    CGContext::translate_ctm(Some(context), x - left, y - top);
    CGContext::scale_ctm(Some(context), ratio, ratio);
    draw(
        context,
        font,
        &[glyph],
        &[[0.0, 0.0]],
        &CGColor::new_srgb(1.0, 1.0, 1.0, 1.0),
        smooth,
    );
    let pixels = bitmap.into_pixels();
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

impl Letters for MacFonts {
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
        size(&self.badge(lettering), text)
    }

    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
        let font = self.badge(&sign.lettering);
        // SAFETY: a plain measure of a font.
        let ascent = unsafe { font.ascent() };
        paint::sign(self, &pieces(&font, &sign.text), ascent, sign, room, ratio)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The font of macOS for terminals at `size` points.
    pub fn sized(size: CGFloat, zoom: i32) -> Choice {
        Choice {
            font: Font(font("", size + f64::from(zoom))),
            emoji: String::new(),
            smooth: true,
        }
    }

    pub fn choice() -> Choice {
        sized(13.0, 0)
    }

    #[test]
    fn the_monospaced_font_of_macos_has_cells_of_one_width() {
        let choice = choice();
        let cell = choice.cell(0, 2.0);
        assert!(cell.width > 5.0 && cell.width < 12.0, "{cell:?}");
        assert!(cell.height > cell.ascent && cell.ascent > 5.0, "{cell:?}");
        let (narrow, _) = choice.text_size("iiii");
        let (wide, high) = choice.text_size("MMMM");
        assert!((narrow - wide).abs() < 0.01 && high > 10.0, "{narrow} {wide} {high}");
        let zoomed = sized(13.0, 3);
        assert!(zoomed.cell(0, 1.0).width > choice.cell(0, 1.0).width);
    }

    #[test]
    fn a_text_takes_its_glyphs_from_the_fonts_that_have_them() {
        let fonts = MacFonts::new(&choice());
        let regular = fonts.font(Face::Regular).unwrap();
        assert!(fonts.glyph(&regular, 'a').is_some());
        assert_eq!(fonts.glyph(&regular, '\u{e000}'), None, "a character of nobody");
        let pieces = fonts.shape(Face::Regular, "ab");
        let [piece] = pieces.as_slice() else {
            panic!("one font for both");
        };
        assert!(fonts.same(&piece.font, &regular));
        let [(_, first), (_, second)] = piece.glyphs.as_slice() else {
            panic!("two glyphs");
        };
        assert_eq!(*first, (0.0, 0.0));
        assert!(second.0 > 5.0 && second.1 == 0.0, "{second:?}");
        // Another font for what the monospaced one lacks.
        let mixed = fonts.shape(Face::Regular, "a\u{1f600}");
        assert!(mixed.len() >= 2 && !fonts.same(&mixed[1].font, &regular));
        assert!(fonts.shape(Face::Regular, "").is_empty());
        assert!(fonts.font(Face::Emoji).is_none(), "none where the user set none");
        let bold = fonts.font(Face::Bold).unwrap();
        assert!(!fonts.same(&bold, &regular));
    }

    #[test]
    fn a_glyph_is_drawn_white_where_it_has_ink() {
        let fonts = MacFonts::new(&choice());
        let font = fonts.font(Face::Regular).unwrap();
        let glyph = fonts.glyph(&font, 'H').unwrap();
        let spot = Spot {
            place: (10.0, 20.0),
            pixel: (20, 40),
            ratio: 2.0,
        };
        let raster = fonts.raster(&font, glyph, spot);
        assert!(raster.width > 4 && raster.top < -10 && raster.left >= -2, "{raster:?}");
        assert!(raster.pixels.contains(&u32::MAX), "solid white in the stems");
        assert!(!raster.own_colors);
        let space = fonts.glyph(&font, ' ').unwrap();
        assert_eq!(fonts.raster(&font, space, spot), Raster::default());
    }
}
