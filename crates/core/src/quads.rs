// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The frames of a terminal as geometry, for an interface that draws them on the graphics card:
//! two triangles for each fill and glyph, in the order in which the frame paints them. A glyph
//! takes its pixels from an [`Atlas`] that holds it once; a fill takes a white pixel of it.
//!
//! The geometry is kept for each line of the screen: a frame of lines that changed builds only
//! theirs. It goes to the graphics card in bands of a few lines, so that a key uploads the
//! corners of its band, not those of the whole screen. An interface does for each frame:
//!
//! 1. [`Quads::begin`], then [`Quads::whole`] for all of it, or where [`Quads::keeps`] is false;
//! 2. [`Quads::background`] and [`Quads::lines`];
//! 3. [`Quads::finish`]: where that is false, the frame has to be drawn another way, after
//!    [`Quads::clear`];
//! 4. for each [`Layer`] and each of its [`Quads::bands`], [`Quads::room`] and
//!    [`Quads::write`], into a buffer of its own that stays from frame to frame;
//! 5. uploads what [`Atlas::take_fresh`] gives, and draws the buffers in that order.
//!
//! The badge of a whole frame goes to [`Quads::badge`]. It is an image of its own, which lies over
//! the background at [`Quads::badge_area`], with the pixels that [`Quads::take_badge`] gives.

use alacritty_terminal::vte::ansi::Rgb;

use crate::atlas::{Area, Atlas, Shown};
use crate::badge::{self, Letters, Sign};
use crate::canvas::{Canvas, Glyphs, Run};
use crate::fonts::{Face, FontId, Fonts, Source};
use crate::render::{LinePaints, Paint, Rect};
use crate::screen::Sheet;
use crate::stats;

/// A corner of a triangle, as the graphics card takes it: its place in pixels of the interface
/// and then its place in the atlas from 0 to 1, each as the bits of two `f32`; four bytes of
/// color, red, green, blue and alpha, with the alpha multiplied in; a byte that tells what the
/// fragment shader does, [`SHAPED`], [`CORRECTED`] or [`OWN_COLORS`], and the red, green and blue
/// behind a glyph.
pub type Corner = [u32; 6];

/// The atlas shapes the color.
pub const SHAPED: u8 = 0;
/// As [`SHAPED`], and the color is mixed with that behind it in linear light, as painters do with
/// text in some fonts; see [`Source::corrects`].
pub const CORRECTED: u8 = 128;
/// The atlas gives the colors, as for an emoji.
pub const OWN_COLORS: u8 = 255;

/// What a frame draws one after the other. The badge of a terminal lies over the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Background,
    /// What lies under the glyphs of the lines.
    Under,
    Glyphs,
    /// What lies over the glyphs, as the cursor.
    Over,
}

impl Layer {
    /// From the back to the front, as they are drawn.
    pub const ALL: [Self; 4] = [Self::Background, Self::Under, Self::Glyphs, Self::Over];
}

/// The corners of a line in a layer.
#[derive(Default)]
struct Piece {
    corners: Vec<Corner>,
    /// How wide the atlas was that their places in it are parts of.
    side: u32,
    /// Built since its band was written.
    fresh: bool,
}

/// The pieces of a layer, and its bands.
#[derive(Default)]
struct Stack {
    /// The first `count` belong to the frame; the rest keep their memory.
    pieces: Vec<Piece>,
    count: usize,
    /// How many corners each band showed when it was written. One for each buffer that the
    /// interface has, also for bands that the frame has no lines for any more.
    shown: Vec<usize>,
}

/// A frame as rectangles for a graphics card, with the atlas that the glyphs come from.
#[derive(Default)]
pub struct Quads {
    atlas: Atlas,
    background: Stack,
    under: Stack,
    glyphs: Stack,
    over: Stack,
    /// The last badge, also where the frame has none.
    badge: Option<badge::Image>,
    badged: bool,
    /// The generation of the atlas that the whole frame was built with whose lines the pieces
    /// hold, or none where they hold no frame.
    built: Option<u64>,
    whole: bool,
    failed: bool,
}

impl Quads {
    /// The lines of a band.
    pub const BAND: usize = 8;

    /// The steps in which a buffer grows and shrinks, in corners, so that it keeps its memory from
    /// frame to frame: small in the GUI test, so that its frames make it grow and shrink.
    const STEP: usize = if cfg!(feature = "test-hooks") { 6 * 64 } else { 6 * 512 };

    /// Begins a frame; `ratio` and `most` as for [`Atlas::begin`].
    pub fn begin(&mut self, ratio: f64, most: u32) {
        self.atlas.begin(ratio, most);
        self.whole = false;
        self.failed = false;
    }

    /// Whether lines that changed are enough for the frame begun: the last one is still there,
    /// and its glyphs are.
    #[must_use]
    pub fn keeps(&self) -> bool {
        self.built == Some(self.atlas.generation())
    }

    /// Makes the frame a whole one, with nothing on it yet.
    pub fn whole(&mut self) {
        self.whole = true;
        self.badged = false;
        for layer in Layer::ALL {
            self.stack_mut(layer).count = 0;
        }
        self.background.count = usize::from(self.background.piece(0, self.atlas.side()).is_some());
    }

    /// Whether the last frame changed everything, so that nothing of the one before can stay.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// Fills `rect` under all lines of a whole frame.
    pub fn background(&mut self, rect: &Rect, color: Rgb) {
        if let Some(piece) = self.background.pieces.first_mut() {
            piece.fill(rect, color, u8::MAX);
        }
    }

    /// Gives a whole frame a badge, which is drawn only where it is another one than the last.
    pub fn badge(&mut self, letters: &impl Letters, sign: &Sign) {
        let ratio = self.atlas.ratio();
        if !self.badge.as_ref().is_some_and(|badge| badge.shows(sign, ratio)) {
            self.badge = Some(badge::Image::new(letters, sign, ratio));
        }
        self.badged = true;
    }

    /// Where the badge of the frame goes, in pixels of the device; empty without one.
    #[must_use]
    pub fn badge_area(&self) -> Area {
        let shown = self.badge.as_ref().filter(|_| self.badged);
        shown.map_or_else(Area::default, |badge| badge.area)
    }

    /// The pixels of the badge, as [`crate::atlas::Raster`] has them, where they are not those of
    /// the last call.
    pub fn take_badge(&mut self) -> Option<Vec<u32>> {
        let shown = self.badge.as_mut().filter(|_| self.badged);
        shown.and_then(|badge| badge.pixels.take())
    }

    /// Builds each of `lines` from its `paints`, as [`crate::render::lines_apart`] gives them, over
    /// the color `paper` of the background, or nothing where that lets the desktop through.
    pub fn lines<S: Source>(
        &mut self,
        glyphs: &mut Glyphs<S>,
        paints: &[Paint],
        lines: &[LinePaints],
        paper: Option<Rgb>,
    ) {
        for line in lines {
            let Ok(index) = usize::try_from(line.line) else {
                continue;
            };
            let layers = [
                (&mut self.under, &line.under),
                (&mut self.glyphs, &line.glyphs),
                (&mut self.over, &line.over),
            ];
            for (stack, range) in layers {
                if self.whole {
                    stack.count = stack.count.max(index + 1);
                } else if index >= stack.count {
                    // A line that the frame before did not have: the screen changed.
                    self.failed = true;
                }
                if self.failed {
                    return;
                }
                let Some(piece) = stack.piece(index, self.atlas.side()) else {
                    continue;
                };
                let mut pen = Pen {
                    piece,
                    atlas: &mut self.atlas,
                    full: false,
                };
                glyphs.draw(paints.get(range.clone()).unwrap_or_default(), paper, &mut pen);
                self.failed = pen.full;
            }
        }
    }

    /// Whether the frame can be shown. Where it cannot, as its glyphs do not fit in the atlas or
    /// it lacks lines, a whole one can, or it has to be drawn another way.
    #[must_use]
    pub fn finish(&mut self) -> bool {
        if self.failed {
            return false;
        }
        if self.whole {
            self.built = Some(self.atlas.generation());
        }
        for layer in Layer::ALL {
            let stack = self.stack_mut(layer);
            let bands = stack.count.div_ceil(Self::BAND);
            if stack.shown.len() < bands {
                stack.shown.resize(bands, 0);
            }
        }
        true
    }

    /// Forgets the frame, for an interface that emptied its buffers: the next one is whole.
    pub fn clear(&mut self) {
        self.built = None;
        for layer in Layer::ALL {
            self.stack_mut(layer).shown.fill(0);
        }
    }

    /// How many bands a layer has, each with a buffer of its own. Never less than before.
    #[must_use]
    pub fn bands(&self, layer: Layer) -> usize {
        self.stack(layer).shown.len()
    }

    /// How many corners the buffer of a band has to have room for, which now has it for `room`
    /// corners; nothing where the band shows what it did.
    #[must_use]
    pub fn room(&self, layer: Layer, band: usize, room: usize) -> Option<usize> {
        let stack = self.stack(layer);
        let shown = stack.shown.get(band).copied().unwrap_or(0);
        let (mut total, mut changed, mut lines) = (0, false, 0);
        for piece in stack.band(band) {
            total += piece.corners.len();
            changed |= piece.fresh || piece.side != self.atlas.side();
            lines += 1;
        }
        // A band below the last line shows nothing any more.
        if !changed && (lines > 0 || shown == 0) {
            return None;
        }
        Some(if total > room || total + 2 * Self::STEP < room {
            (total / Self::STEP + 1) * Self::STEP
        } else {
            room
        })
    }

    /// Writes the corners of a band into its buffer, as the words of one [`Corner`] after the
    /// other, with as much room as [`Self::room`] told; `anew` where its memory is not that of the
    /// last time. Corners past those of the band are all zero, and their triangles cover nothing.
    pub fn write(&mut self, layer: Layer, band: usize, buffer: &mut [u32], anew: bool) {
        let side = self.atlas.side();
        let stack = self.stack_mut(layer);
        let mut rest = &mut *buffer;
        let mut total = 0;
        for piece in stack.band_mut(band) {
            piece.fit(side);
            piece.fresh = false;
            let words = piece.corners.as_flattened();
            let Some((to, after)) = std::mem::take(&mut rest).split_at_mut_checked(words.len()) else {
                break;
            };
            to.copy_from_slice(words);
            total += piece.corners.len();
            rest = after;
        }
        if let Some(shown) = stack.shown.get_mut(band) {
            let stale = if anew {
                rest.len()
            } else {
                shown.saturating_sub(total) * size_of::<Corner>() / 4
            };
            rest.iter_mut().take(stale).for_each(|word| *word = 0);
            *shown = total;
        }
    }

    #[must_use]
    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    pub fn atlas_mut(&mut self) -> &mut Atlas {
        &mut self.atlas
    }

    fn stack(&self, layer: Layer) -> &Stack {
        match layer {
            Layer::Background => &self.background,
            Layer::Under => &self.under,
            Layer::Glyphs => &self.glyphs,
            Layer::Over => &self.over,
        }
    }

    fn stack_mut(&mut self, layer: Layer) -> &mut Stack {
        match layer {
            Layer::Background => &mut self.background,
            Layer::Under => &mut self.under,
            Layer::Glyphs => &mut self.glyphs,
            Layer::Over => &mut self.over,
        }
    }
}

impl<S: Source + Letters> Sheet<S> for Quads {
    fn begin(&mut self, ratio: f64, most: u32) {
        self.begin(ratio, most);
    }

    fn keeps(&self) -> bool {
        self.keeps()
    }

    fn whole(&mut self) {
        self.whole();
    }

    fn background(&mut self, rect: &Rect, color: Rgb) {
        self.background(rect, color);
    }

    fn badge(&mut self, letters: &S, sign: &Sign) {
        self.badge(letters, sign);
    }

    fn lines(&mut self, glyphs: &mut Glyphs<S>, paints: &[Paint], lines: &[LinePaints], paper: Option<Rgb>) {
        self.lines(glyphs, paints, lines, paper);
    }

    fn finish(&mut self) -> bool {
        self.finish()
    }

    fn clear(&mut self) {
        self.clear();
    }
}

impl Stack {
    /// The piece of a line, emptied to be built for an atlas that is `side` wide.
    fn piece(&mut self, line: usize, side: u32) -> Option<&mut Piece> {
        if self.pieces.len() <= line {
            self.pieces.resize_with(line + 1, Piece::default);
        }
        let piece = self.pieces.get_mut(line)?;
        piece.corners.clear();
        piece.side = side;
        piece.fresh = true;
        Some(piece)
    }

    fn band(&self, band: usize) -> impl Iterator<Item = &Piece> {
        let pieces = self.pieces.iter().take(self.count);
        pieces.skip(band * Quads::BAND).take(Quads::BAND)
    }

    fn band_mut(&mut self, band: usize) -> impl Iterator<Item = &mut Piece> {
        let pieces = self.pieces.iter_mut().take(self.count);
        pieces.skip(band * Quads::BAND).take(Quads::BAND)
    }
}

impl Piece {
    fn fill(&mut self, rect: &Rect, color: Rgb, alpha: u8) {
        let (x, y) = Atlas::WHITE;
        let white = [f64::from(x), f64::from(y), 0.0, 0.0];
        self.quad(
            [rect.x, rect.y, rect.width, rect.height],
            white,
            look(color, alpha, SHAPED, 0),
        );
        stats::count(stats::Count::GpuFills);
    }

    /// Two triangles over `place`, in pixels of the interface, with `source` of the atlas, in its
    /// pixels; each as the left, the top, the width and the height.
    fn quad(&mut self, place: [f64; 4], source: [f64; 4], [color, kind]: [u32; 2]) {
        // The atlas is a power of two wide: this is exact.
        let part = 1.0 / self.side as f32;
        let edges = |[left, top, width, height]: [f64; 4]| [left, top, left + width, top + height].map(|at| at as f32);
        let [left, top, right, bottom] = edges(place).map(f32::to_bits);
        let [from_left, from_top, from_right, from_bottom] = edges(source).map(|at| (at * part).to_bits());
        let upper_left = [left, top, from_left, from_top, color, kind];
        let upper_right = [right, top, from_right, from_top, color, kind];
        let lower_left = [left, bottom, from_left, from_bottom, color, kind];
        let lower_right = [right, bottom, from_right, from_bottom, color, kind];
        self.corners.extend_from_slice(&[
            upper_left,
            upper_right,
            lower_left,
            upper_right,
            lower_right,
            lower_left,
        ]);
    }

    /// Makes the places in the atlas parts of one that is `side` wide: it grew since.
    fn fit(&mut self, side: u32) {
        if self.side == side {
            return;
        }
        let part = self.side as f32 / side as f32;
        for [_, _, across, down, _, _] in &mut self.corners {
            *across = (f32::from_bits(*across) * part).to_bits();
            *down = (f32::from_bits(*down) * part).to_bits();
        }
        self.side = side;
    }
}

/// The color and what the shader does, as a [`Corner`] has them.
fn look(color: Rgb, alpha: u8, kind: u8, behind: u32) -> [u32; 2] {
    let channel = |value: u8| (u16::from(value) * u16::from(alpha) / 255) as u8;
    let [_, red, green, blue] = behind.to_be_bytes();
    [
        u32::from_ne_bytes([channel(color.r), channel(color.g), channel(color.b), alpha]),
        u32::from_ne_bytes([kind, red, green, blue]),
    ]
}

/// Draws into a piece, with glyphs from the atlas.
struct Pen<'a> {
    piece: &'a mut Piece,
    atlas: &'a mut Atlas,
    /// A glyph did not fit in the atlas. What comes after it is not drawn either.
    full: bool,
}

impl Pen<'_> {
    /// Draws a glyph or a text, in colors that are [corrected](CORRECTED) if `corrects` and what
    /// lies behind it is known.
    fn tile(&mut self, shown: Shown, color: Rgb, behind: u32, corrects: bool) {
        if shown.area.is_empty() {
            return;
        }
        let kind = if shown.own_colors {
            OWN_COLORS
        } else if corrects && behind != 0 {
            CORRECTED
        } else {
            SHAPED
        };
        let ratio = self.atlas.ratio();
        let (width, height) = (f64::from(shown.area.width), f64::from(shown.area.height));
        let corner = (f64::from(shown.corner.0), f64::from(shown.corner.1));
        self.piece.quad(
            [corner.0 / ratio, corner.1 / ratio, width / ratio, height / ratio],
            [f64::from(shown.area.left), f64::from(shown.area.top), width, height],
            look(color, u8::MAX, kind, behind),
        );
    }
}

impl<S: Source> Canvas<S> for Pen<'_> {
    fn fill(&mut self, rect: &Rect, color: Rgb, alpha: u8) {
        self.piece.fill(rect, color, alpha);
    }

    fn glyphs(&mut self, fonts: &Fonts<S>, font: &S::Font, run: &Run) {
        if self.full {
            return;
        }
        let corrects = fonts.source().corrects(font, self.atlas.ratio());
        for ((glyph, place), behind) in run.glyphs.iter().zip(&run.places).zip(&run.behind) {
            // On the steps that a painter places glyphs on; few, so that the atlas holds few of
            // each.
            let [x, y] = place.map(|at| (at * 64.0).floor() / 64.0);
            let Some(shown) = fonts.tile(self.atlas, run.font, *glyph, (x, y)) else {
                self.full = true;
                return;
            };
            self.tile(shown, run.color, *behind, corrects);
        }
        stats::count(stats::Count::GpuRuns);
    }

    fn text(&mut self, fonts: &Fonts<S>, face: Face, text: &str, place: (f64, f64), color: Rgb, behind: u32) {
        if self.full {
            return;
        }
        let Some(shown) = fonts.text_tile(self.atlas, face, text, place) else {
            self.full = true;
            return;
        };
        let font = fonts.font(FontId::Own(face));
        let corrects = font.is_some_and(|font| fonts.source().corrects(font, self.atlas.ratio()));
        self.tile(shown, color, behind, corrects);
        stats::count(stats::Count::GpuTexts);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::atlas::{Raster, Spot};
    use crate::badge::Lettering;
    use crate::badge::tests::{Blocks, badge};
    use crate::fonts::Piece as Laid;
    use crate::render::{FontStyle, Glyph};

    const RATIO: f64 = 1.25;

    /// Fonts whose glyphs are tiles of a size of their own, each pixel with another alpha.
    /// Control characters have none, and are drawn as texts; those from U+2600 on have colors.
    pub(crate) struct Tiles;

    impl Source for Tiles {
        type Font = Face;

        fn font(&self, face: Face) -> Option<Face> {
            (face != Face::Emoji).then_some(face)
        }

        fn glyph(&self, _: &Face, character: char) -> Option<u32> {
            (!character.is_control()).then_some(character.into())
        }

        fn shape(&self, _: Face, _: &str) -> Vec<Laid<Face>> {
            Vec::new()
        }

        fn same(&self, one: &Face, other: &Face) -> bool {
            one == other
        }

        fn corrects(&self, font: &Face, ratio: f64) -> bool {
            *font == Face::Bold && ratio < 2.0
        }

        fn raster(&self, font: &Face, glyph: u32, _: Spot) -> Raster {
            if glyph == u32::from(' ') {
                return Raster::default();
            }
            let width = 8 + glyph % 5 + u32::from(*font == Face::Bold);
            let pixels = (0..width * (12 + glyph % 3)).map(|at| {
                let alpha = 1 + (at * 7 + glyph) % 255;
                alpha << 24 | alpha << 16 | alpha << 8 | alpha
            });
            Raster {
                left: -1,
                top: -10,
                width,
                pixels: pixels.collect(),
                own_colors: (0x2600..0x2700).contains(&glyph),
            }
        }

        fn raster_text(&self, _: Face, text: &str, _: Spot) -> Raster {
            let width = 3 + text.len() as u32;
            Raster {
                left: 0,
                top: -2,
                width,
                pixels: vec![0x8080_8080; width as usize * 2],
                own_colors: false,
            }
        }
    }

    impl Letters for Tiles {
        fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
            Blocks::default().size(lettering, text)
        }

        fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
            Blocks::default().draw(sign, room, ratio)
        }
    }

    /// What an interface has on the graphics card: a buffer for each band, kept from frame to
    /// frame.
    #[derive(Default)]
    pub(crate) struct Card {
        buffers: HashMap<(usize, usize), Vec<u32>>,
        written: Vec<(Layer, usize)>,
    }

    /// Something that shows: its place, the first two of the four corners apart, the color, what
    /// the shader does, and the pixels that it takes from the atlas.
    pub(crate) type Seen = ([u32; 4], [u8; 4], [u8; 4], Vec<u32>);

    impl Card {
        /// Takes what changed. The memory that a buffer gets holds anything.
        pub(crate) fn take(&mut self, quads: &mut Quads) {
            self.written.clear();
            for (number, layer) in Layer::ALL.into_iter().enumerate() {
                for band in 0..quads.bands(layer) {
                    let buffer = self.buffers.entry((number, band)).or_default();
                    let Some(room) = quads.room(layer, band, buffer.len() / 6) else {
                        continue;
                    };
                    let anew = room * 6 != buffer.len();
                    if anew {
                        *buffer = vec![0x3f12_3456; room * 6];
                    }
                    quads.write(layer, band, buffer, anew);
                    self.written.push((layer, band));
                }
            }
        }

        /// What shows, in the order in which it is drawn.
        pub(crate) fn seen(&self, atlas: &Atlas) -> Vec<Seen> {
            let mut buffers: Vec<_> = self.buffers.iter().collect();
            buffers.sort_by_key(|(place, _)| **place);
            let corners = buffers.into_iter().flat_map(|(_, buffer)| buffer.as_chunks::<6>().0);
            let corners: Vec<Corner> = corners.copied().collect();
            let mut seen = Vec::new();
            for quad in corners.as_chunks::<6>().0 {
                let [one, two, three, again_two, four, again_three] = quad;
                if quad.iter().all(|corner| *corner == [0; 6]) {
                    continue;
                }
                assert_eq!((two, three), (again_two, again_three));
                assert_eq!((one[0], one[1], four[0], four[1]), (three[0], two[1], two[0], three[1]));
                assert_eq!((one[2], one[3], four[2], four[3]), (three[2], two[3], two[2], three[3]));
                assert!(quad.iter().all(|corner| corner[4..] == one[4..]));
                let side = atlas.side();
                let at = |word: u32| f32::from_bits(word) * side as f32;
                let (left, top, right, bottom) = (at(one[2]), at(one[3]), at(four[2]), at(four[3]));
                assert!(right <= side as f32 && bottom <= side as f32, "in the atlas");
                let pixel = |x: u32, y: u32| atlas.pixels()[(y * side + x) as usize];
                let pixels = if left.to_bits() == right.to_bits() {
                    // A point, which the card looks up in the pixel that it lies in.
                    vec![pixel(left as u32, top as u32)]
                } else {
                    (top as u32..bottom as u32)
                        .flat_map(|y| (left as u32..right as u32).map(move |x| (x, y)))
                        .map(|(x, y)| pixel(x, y))
                        .collect()
                };
                let place = [one[0], one[1], four[0], four[1]];
                seen.push((place, one[4].to_ne_bytes(), one[5].to_ne_bytes(), pixels));
            }
            seen
        }
    }

    fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    fn text(x: f64, y: f64, text: &str, bold: bool, behind: Option<Rgb>) -> Paint {
        Paint::Text {
            x,
            y,
            text: Glyph::Text(text.to_owned()),
            color: rgb(10, 20, 30),
            font: FontStyle {
                bold,
                ..FontStyle::default()
            },
            behind,
        }
    }

    /// A line of a screen: a fill under the text, the text, and a shade over it.
    fn line(number: i32, characters: &str, out: &mut Vec<Paint>) -> LinePaints {
        let start = out.len();
        let y = f64::from(number) * 20.0;
        let count = characters.chars().count();
        if count > 1 {
            out.push(Paint::Fill(rect(0.0, y, 9.0, 20.0), rgb(1, 2, count as u8)));
        }
        let glyphs = out.len();
        for (at, character) in characters.chars().enumerate() {
            let behind = (at % 2 == 1).then_some(rgb(7, 8, 9));
            out.push(text(
                at as f64 * 9.0,
                y + 15.0,
                &character.to_string(),
                at % 3 == 2,
                behind,
            ));
        }
        let over = out.len();
        if count % 2 == 1 {
            out.push(Paint::Shade(rect(9.0, y, 9.0, 20.0), rgb(200, 100, 50), 128));
        }
        LinePaints {
            line: number,
            under: start..glyphs,
            glyphs: glyphs..over,
            over: over..out.len(),
        }
    }

    const PAPER: Rgb = Rgb { r: 40, g: 50, b: 60 };

    /// A frame of the lines `changed` of a screen, or all of it. False where it has to be drawn
    /// another way.
    fn frame(
        quads: &mut Quads,
        glyphs: &mut Glyphs<Tiles>,
        screen: &[String],
        changed: Option<&[usize]>,
        most: u32,
    ) -> bool {
        quads.begin(RATIO, most);
        if let Some(changed) = changed.filter(|_| quads.keeps()) {
            let mut paints = Vec::new();
            let lines: Vec<_> = changed
                .iter()
                .map(|at| line(*at as i32, &screen[*at], &mut paints))
                .collect();
            quads.lines(glyphs, &paints, &lines, Some(PAPER));
            if quads.finish() {
                return true;
            }
            quads.begin(RATIO, most);
        }
        let mut paints = Vec::new();
        let lines: Vec<_> = screen
            .iter()
            .enumerate()
            .map(|(at, characters)| line(at as i32, characters, &mut paints))
            .collect();
        quads.whole();
        quads.background(&rect(0.0, 0.0, 900.0, 500.0), PAPER);
        quads.lines(glyphs, &paints, &lines, Some(PAPER));
        quads.finish()
    }

    fn tiles() -> Glyphs<Tiles> {
        Glyphs::new(Fonts::new(Tiles))
    }

    fn screen(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn fills_glyphs_and_texts_become_triangles() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let paints = [
            Paint::Shade(rect(8.0, 16.0, 4.0, 2.0), rgb(255, 100, 0), 51),
            text(8.0, 16.0, "A", false, None),
            text(16.0, 16.0, "B", true, Some(rgb(1, 2, 3))),
            text(24.0, 16.0, "\u{2600}", true, None),
            text(32.0, 16.0, " ", false, None),
            text(40.0, 16.0, "\u{1}", true, None),
        ];
        let lines = [LinePaints {
            line: 0,
            under: 0..1,
            glyphs: 1..6,
            over: 6..6,
        }];
        quads.begin(RATIO, 4096);
        quads.whole();
        quads.lines(&mut glyphs, &paints, &lines, Some(PAPER));
        assert!(quads.finish());
        card.take(&mut quads);
        let seen = card.seen(quads.atlas());
        let place = |left: f64, top: f64, width: f64, height: f64| {
            [left, top, left + width, top + height].map(|at| (at as f32).to_bits())
        };
        let looks: Vec<_> = seen
            .iter()
            .map(|(place, color, kind, pixels)| (*place, *color, *kind, pixels.len()))
            .collect();
        // A text without glyphs comes before the glyphs that wait for more of their color.
        // 65, 66 and 0x2600 as numbers give the sizes; a corner is 1 pixel to the left of that of
        // the point and 10 above it, in pixels of the device.
        let text = [10, 20, 30, 255];
        assert_eq!(
            looks,
            [
                (place(8.0, 16.0, 4.0, 2.0), [51, 20, 0, 51], [SHAPED, 0, 0, 0], 1),
                (
                    place(50.0 / RATIO, 18.0 / RATIO, 4.0 / RATIO, 2.0 / RATIO),
                    text,
                    [CORRECTED, 40, 50, 60],
                    8
                ),
                (
                    place(9.0 / RATIO, 10.0 / RATIO, 8.0 / RATIO, 14.0 / RATIO),
                    text,
                    [SHAPED, 40, 50, 60],
                    112
                ),
                (
                    place(19.0 / RATIO, 10.0 / RATIO, 10.0 / RATIO, 12.0 / RATIO),
                    text,
                    [CORRECTED, 1, 2, 3],
                    120
                ),
                (
                    place(29.0 / RATIO, 10.0 / RATIO, 12.0 / RATIO, 14.0 / RATIO),
                    text,
                    [OWN_COLORS, 40, 50, 60],
                    168
                ),
            ]
        );
        assert_eq!(seen[0].3, [u32::MAX], "a fill is white");
        assert_eq!(
            seen[2].3,
            Tiles
                .raster(
                    &Face::Regular,
                    65,
                    Spot {
                        place: (0.0, 0.0),
                        pixel: (0, 0),
                        ratio: 1.0
                    }
                )
                .pixels
        );
    }

    #[test]
    fn text_is_corrected_only_over_a_known_color_and_at_the_ratio_of_the_font() {
        for (ratio, paper, expected) in [
            (1.0, Some(PAPER), CORRECTED),
            (1.0, None, SHAPED),
            (2.0, Some(PAPER), SHAPED),
        ] {
            for character in ["a", "\u{1}"] {
                let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
                quads.begin(ratio, 4096);
                quads.whole();
                let line = LinePaints {
                    line: 0,
                    under: 0..0,
                    glyphs: 0..1,
                    over: 1..1,
                };
                quads.lines(&mut glyphs, &[text(0.0, 20.0, character, true, None)], &[line], paper);
                assert!(quads.finish());
                card.take(&mut quads);
                let kinds: Vec<u8> = card.seen(quads.atlas()).iter().map(|seen| seen.2[0]).collect();
                assert_eq!(kinds, [expected], "{ratio} {paper:?} {character:?}");
            }
        }
    }

    #[test]
    fn a_glyph_goes_to_the_pixel_of_its_step() {
        // 8.8 is pixel 11 at this ratio, but painters put a glyph on a sixty-fourth of a pixel of
        // the interface before that, which lies in pixel 10.
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        quads.begin(RATIO, 4096);
        quads.whole();
        let line = LinePaints {
            line: 0,
            under: 0..0,
            glyphs: 0..1,
            over: 1..1,
        };
        quads.lines(&mut glyphs, &[text(8.8, 16.0, "A", false, None)], &[line], None);
        assert!(quads.finish());
        card.take(&mut quads);
        let seen = card.seen(quads.atlas());
        assert_eq!(
            seen.first().map(|seen| seen.0[0]),
            Some(((9.0 / RATIO) as f32).to_bits())
        );
    }

    #[test]
    fn a_frame_is_whole_after_another_ratio_or_one_drawn_another_way() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let long = vec!["abc".to_owned(); 20];
        assert!(frame(&mut quads, &mut glyphs, &long, None, 4096));
        card.take(&mut quads);
        quads.begin(RATIO, 4096);
        assert!(quads.keeps());
        quads.begin(2.0, 4096);
        assert!(!quads.keeps(), "its glyphs have another size");
        assert!(frame(&mut quads, &mut glyphs, &long, None, 4096));
        card.take(&mut quads);
        quads.clear();
        card.buffers.clear();
        quads.begin(RATIO, 4096);
        assert!(!quads.keeps(), "the buffers are empty");
        // The bands that the next frame has no lines for stay empty, and nothing is written there.
        let short = screen(&["abc"]);
        assert!(frame(&mut quads, &mut glyphs, &short, None, 4096));
        card.take(&mut quads);
        assert!(card.written.iter().all(|(_, band)| *band == 0), "{:?}", card.written);
        assert!(card.seen(quads.atlas()) == anew(&short), "as a new one");
    }

    #[test]
    fn a_line_that_changed_writes_only_its_band() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let mut shown = vec!["abc".to_owned(); 20];
        assert!(!quads.keeps(), "nothing is there yet");
        assert!(frame(&mut quads, &mut glyphs, &shown, None, 4096));
        assert!(quads.is_whole());
        card.take(&mut quads);
        assert_eq!(card.written.len(), 1 + 3 * 3);
        card.take(&mut quads);
        assert!(card.written.is_empty(), "nothing changed since");
        shown[9] = "abca".to_owned();
        assert!(frame(&mut quads, &mut glyphs, &shown, Some(&[9]), 4096));
        assert!(!quads.is_whole());
        card.take(&mut quads);
        assert_eq!(card.written, [(Layer::Under, 1), (Layer::Glyphs, 1), (Layer::Over, 1)]);
    }

    #[test]
    fn the_background_stays_when_the_atlas_grows_for_a_line() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let mut shown = screen(&["a", "b"]);
        assert!(frame(&mut quads, &mut glyphs, &shown, None, 4096));
        card.take(&mut quads);
        let side = quads.atlas().side();
        shown[1] = ('\u{4e00}'..'\u{5600}').collect();
        assert!(frame(&mut quads, &mut glyphs, &shown, Some(&[1]), 4096));
        assert!(
            !quads.is_whole() && quads.atlas().side() > side,
            "the atlas grew in a frame of lines"
        );
        card.take(&mut quads);
        let seen = card.seen(quads.atlas());
        assert_eq!((seen[0].1, &seen[0].3), ([40, 50, 60, 255], &vec![u32::MAX]));
    }

    #[test]
    fn a_frame_fails_where_the_atlas_is_full_or_a_line_is_new() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let small = screen(&["a", "b"]);
        assert!(frame(&mut quads, &mut glyphs, &small, None, 512));
        card.take(&mut quads);
        // More lines than the frame before has.
        quads.begin(RATIO, 512);
        let mut paints = Vec::new();
        let third = [line(2, "c", &mut paints)];
        quads.lines(&mut glyphs, &paints, &third, None);
        assert!(!quads.finish());
        // More glyphs than the atlas holds.
        let full = vec![('\u{4e00}'..'\u{5600}').collect::<String>(), "a".to_owned()];
        assert!(!frame(&mut quads, &mut glyphs, &full, None, 512));
        quads.clear();
        card.buffers.clear();
        // The next frame begins with an empty atlas, as a whole one.
        quads.begin(RATIO, 512);
        assert!(!quads.keeps());
        assert!(frame(&mut quads, &mut glyphs, &small, Some(&[0]), 512));
        assert!(quads.is_whole());
        card.take(&mut quads);
        assert!(card.seen(quads.atlas()) == anew(&small), "as a new one");
    }

    /// What a screen shows that is drawn for the first time.
    fn anew(screen: &[String]) -> Vec<Seen> {
        let (mut quads, mut card) = (Quads::default(), Card::default());
        assert!(frame(&mut quads, &mut tiles(), screen, None, 4096));
        card.take(&mut quads);
        card.seen(quads.atlas())
    }

    /// Any frames one after the other, with lines that come, go and change, an atlas that grows
    /// and starts again, show what each shows drawn for the first
    /// time.
    #[test]
    fn frames_after_others_show_what_they_show_alone() {
        let mut seed = 1_u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % below
        };
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let mut shown = vec![String::new(); 12];
        let (mut partly, mut whole, mut again, mut grown) = (0, 0, 0, 0);
        for _ in 0..400 {
            let resized = random(20) == 0;
            if resized {
                shown.resize(1 + random(30), "new".to_owned());
            }
            let mut changed: Vec<usize> = (0..random(4)).map(|_| random(shown.len())).collect();
            changed.sort_unstable();
            changed.dedup();
            for at in &changed {
                let first = 0x4e00 + random(300) as u32 * 40;
                shown[*at] = (first..first + random(150) as u32).filter_map(char::from_u32).collect();
                if random(3) == 0 {
                    shown[*at] = "a\u{1} \u{2601}".to_owned();
                }
            }
            let side = quads.atlas().side();
            let lines = (!resized).then_some(changed.as_slice());
            assert!(frame(&mut quads, &mut glyphs, &shown, lines, 1024));
            if quads.is_whole() {
                whole += 1;
                again += usize::from(!resized);
            } else {
                partly += 1;
                grown += usize::from(quads.atlas().side() > side);
            }
            card.take(&mut quads);
            assert!(card.seen(quads.atlas()) == anew(&shown), "{partly} {whole} {again}");
        }
        assert!(
            partly > 100 && whole > 10 && again > 2 && grown > 2,
            "{partly} {whole} {again} {grown}"
        );
    }

    #[test]
    fn a_badge_is_drawn_once_for_each_sign_and_ratio() {
        let (mut quads, letters) = (Quads::default(), Blocks::default());
        let sign = |text: &str| Sign::new(&letters, 1, &badge(), text, 200.0, 18.0).unwrap();
        let (one, two) = (sign("a"), sign("ab"));
        let mut shown = |ratio: f64, sign: Option<&Sign>| {
            quads.begin(ratio, 4096);
            quads.whole();
            if let Some(sign) = sign {
                quads.badge(&letters, sign);
            }
            assert!(quads.finish());
            let pixels = quads.take_badge().map(|pixels| pixels.len());
            assert_eq!(quads.take_badge(), None, "taken once");
            (quads.badge_area().width, pixels, letters.drawn.get())
        };
        assert_eq!(shown(1.0, Some(&one)), (10, Some(360), 1));
        assert_eq!(shown(1.0, Some(&one)), (10, None, 1));
        assert_eq!(shown(1.0, None), (0, None, 1));
        assert_eq!(shown(1.0, Some(&one)), (10, None, 1), "still that of before");
        assert_eq!(shown(1.0, Some(&two)), (20, Some(720), 2));
        assert_eq!(shown(2.0, Some(&two)), (40, Some(2880), 3));
    }

    #[test]
    fn the_badge_stays_for_a_frame_of_lines_and_until_it_was_taken() {
        let (mut quads, letters) = (Quads::default(), Blocks::default());
        let sign = Sign::new(&letters, 1, &badge(), "a", 200.0, 18.0).unwrap();
        quads.begin(1.0, 4096);
        quads.whole();
        quads.badge(&letters, &sign);
        // That frame is drawn another way, and nobody takes the badge.
        quads.clear();
        quads.begin(1.0, 4096);
        quads.whole();
        quads.badge(&letters, &sign);
        assert!(quads.finish() && quads.take_badge().is_some());
        quads.begin(1.0, 4096);
        assert!(quads.keeps() && quads.finish());
        assert_eq!(quads.badge_area().width, 10);
    }

    #[test]
    fn a_buffer_keeps_its_room_and_shrinks_in_steps() {
        let (mut quads, mut glyphs, mut card) = (Quads::default(), tiles(), Card::default());
        let step = Quads::STEP / 6;
        let room = |card: &Card| card.buffers[&(2, 0)].len() / 36 / step;
        let mut seen = Vec::new();
        for characters in [1, step - 1, step, 1, 3 * step, step + 1, 1] {
            let shown = ["x".repeat(characters)];
            assert!(frame(&mut quads, &mut glyphs, &shown, None, 4096));
            card.take(&mut quads);
            seen.push(room(&card));
        }
        assert_eq!(seen, [1, 1, 1, 1, 4, 2, 2]);
    }
}
