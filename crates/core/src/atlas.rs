// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The glyphs of a terminal in one image, for an interface that draws them on the graphics card.
//! The platform draws each glyph once, at its place within a pixel of the device: wherever a
//! frame shows it on that place, it covers the same pixels. The image grows as glyphs come, up to
//! the largest texture of the device, and starts again when that is full.

use std::collections::HashMap;

/// Where the platform draws a glyph or a text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The point on the baseline, in pixels of the interface.
    pub place: (f64, f64),
    /// The pixel of the device that holds it.
    pub pixel: (i32, i32),
    /// Pixels of the device for each pixel of the interface.
    pub ratio: f64,
}

/// What the platform drew for a glyph or a text: white on nothing, or in its own colors, as an
/// emoji.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raster {
    /// From the pixel that holds the point to the left and the top of the image.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    /// `0xAARRGGBB` with the alpha multiplied in, line by line.
    pub pixels: Vec<u32>,
    /// Whether the colors stay, also where they are white. Any other color always stays.
    pub own_colors: bool,
}

/// A part of the image, in its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    fn united(self, other: Self) -> Self {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        Self {
            left,
            top,
            width: (self.left + self.width).max(other.left + other.width) - left,
            height: (self.top + self.height).max(other.top + other.height) - top,
        }
    }
}

/// A glyph or a text in the atlas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tile {
    area: Area,
    /// From the pixel that holds the point to the corner of the tile.
    offset: (i32, i32),
    own_colors: bool,
}

/// Where a glyph or a text shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// In the atlas; empty for what has no pixels, as a space.
    pub area: Area,
    /// The pixel of the device where its corner goes.
    pub corner: (i32, i32),
    /// Whether it has colors of its own, rather than to take that of the text.
    pub own_colors: bool,
}

/// A row of tiles of about the same height.
struct Row {
    top: u32,
    height: u32,
    /// Where the next tile goes.
    next: u32,
}

/// An image with every glyph that was drawn so far, for a graphics card to take them from.
pub struct Atlas {
    /// The image is as high as it is wide.
    side: u32,
    most: u32,
    ratio: f64,
    pixels: Vec<u32>,
    rows: Vec<Row>,
    /// Where the next row goes.
    bottom: u32,
    /// By the key of the font, and the glyph with the part of a pixel it is drawn at.
    glyphs: HashMap<(u64, u64), Tile>,
    /// By the key of the font and the part of a pixel, then the text.
    texts: HashMap<(u64, u64), HashMap<String, Tile>>,
    /// How many tiles `texts` holds.
    text_count: usize,
    fresh: Option<Area>,
    full: bool,
    generation: u64,
}

impl Default for Atlas {
    fn default() -> Self {
        let mut atlas = Self {
            side: 0,
            most: Self::MOST,
            ratio: 1.0,
            pixels: Vec::new(),
            rows: Vec::new(),
            bottom: 0,
            glyphs: HashMap::new(),
            texts: HashMap::new(),
            text_count: 0,
            fresh: None,
            full: false,
            generation: 0,
        };
        atlas.start(1.0);
        atlas
    }
}

impl Atlas {
    const START: u32 = 512;
    const MOST: u32 = 4096;
    const MOST_TEXTS: usize = 16_384;

    /// A point of the image whose surroundings are white, for fills: they then come from the
    /// same image as the glyphs, and keep their order.
    pub const WHITE: (u32, u32) = (1, 1);

    /// For a frame at `ratio` pixels of the device for each of the interface, on a device whose
    /// textures can be `most` pixels wide. Starts the image again at another ratio, and where
    /// the last frame did not fit.
    pub fn begin(&mut self, ratio: f64, most: u32) {
        self.most = most.min(Self::MOST);
        if ratio.to_bits() != self.ratio.to_bits() || self.full {
            self.start(ratio);
        }
    }

    /// The pixels of the image, as in [`Raster`].
    #[must_use]
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// How wide and high the image is.
    #[must_use]
    pub fn side(&self) -> u32 {
        self.side
    }

    /// Pixels of the device for each of the interface in this frame.
    #[must_use]
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Counts the times the image started again: places in one before are no places in it.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The part of the image that changed since the last call.
    pub fn take_fresh(&mut self) -> Option<Area> {
        self.fresh.take()
    }

    /// The whole image.
    #[must_use]
    pub fn all(&self) -> Area {
        Area {
            left: 0,
            top: 0,
            width: self.side,
            height: self.side,
        }
    }

    /// Where the glyph of the font `key` shows at `place`, a point on the baseline in pixels of
    /// the interface; `raster` draws it where the atlas lacks it. Nothing where the atlas is full:
    /// the frame has to be drawn another way, and the next one starts the image again.
    pub fn glyph(
        &mut self,
        key: u64,
        glyph: u32,
        place: (f64, f64),
        raster: impl FnOnce(Spot) -> Raster,
    ) -> Option<Shown> {
        let spot = self.spot(place);
        let name = (key, (u64::from(glyph) << 26) | part_of_pixel(&spot));
        let tile = if let Some(tile) = self.glyphs.get(&name) {
            *tile
        } else {
            let tile = self.add(&raster(spot))?;
            self.glyphs.insert(name, tile);
            tile
        };
        Some(shown(tile, &spot))
    }

    /// As [`Self::glyph`], for a text that the platform has no glyphs for.
    pub fn text(
        &mut self,
        key: u64,
        text: &str,
        place: (f64, f64),
        raster: impl FnOnce(Spot) -> Raster,
    ) -> Option<Shown> {
        let spot = self.spot(place);
        let name = (key, part_of_pixel(&spot));
        if let Some(tile) = self.texts.get(&name).and_then(|texts| texts.get(text)) {
            return Some(shown(*tile, &spot));
        }
        let tile = self.add(&raster(spot))?;
        // A program can show texts without end, also such that draw nothing and so take no
        // room: their tiles are forgotten from some number on.
        if self.text_count >= Self::MOST_TEXTS {
            self.texts.clear();
            self.text_count = 0;
        }
        self.texts.entry(name).or_default().insert(text.to_owned(), tile);
        self.text_count += 1;
        Some(shown(tile, &spot))
    }

    fn spot(&self, place: (f64, f64)) -> Spot {
        let pixel = |at: f64| (at * self.ratio).floor() as i32;
        Spot {
            place,
            pixel: (pixel(place.0), pixel(place.1)),
            ratio: self.ratio,
        }
    }

    fn start(&mut self, ratio: f64) {
        self.ratio = ratio;
        self.full = false;
        self.generation += 1;
        self.side = Self::START;
        self.pixels = vec![0; (self.side * self.side) as usize];
        for line in self.pixels.chunks_exact_mut(self.side as usize).take(2) {
            line.iter_mut().take(2).for_each(|pixel| *pixel = u32::MAX);
        }
        self.rows = vec![Row {
            top: 0,
            height: 2,
            next: 3,
        }];
        self.bottom = 3;
        self.glyphs.clear();
        self.texts.clear();
        self.text_count = 0;
        self.fresh = Some(self.all());
    }

    /// Takes the pixels of `raster` that show something, if they fit.
    fn add(&mut self, raster: &Raster) -> Option<Tile> {
        let Some((used, colored)) = used(raster) else {
            return Some(Tile {
                own_colors: raster.own_colors,
                ..Tile::default()
            });
        };
        let Some((left, top)) = self.room(used.width, used.height) else {
            self.full = true;
            return None;
        };
        let from = raster
            .pixels
            .chunks_exact(raster.width as usize)
            .skip(used.top as usize)
            .take(used.height as usize);
        let to = self.pixels.chunks_exact_mut(self.side as usize).skip(top as usize);
        for (from, to) in from.zip(to) {
            let from = from.iter().skip(used.left as usize).take(used.width as usize);
            for (from, to) in from.zip(to.iter_mut().skip(left as usize)) {
                *to = *from;
            }
        }
        let area = Area { left, top, ..used };
        self.fresh = Some(self.fresh.map_or(area, |fresh| fresh.united(area)));
        Some(Tile {
            area,
            offset: (raster.left + used.left as i32, raster.top + used.top as i32),
            own_colors: raster.own_colors || colored,
        })
    }

    /// A place for a tile of this size, with a pixel between tiles; the image grows for it.
    fn room(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        loop {
            let side = self.side;
            // A row of a height that the tile does not waste much of.
            let row = self
                .rows
                .iter_mut()
                .find(|row| height <= row.height && height * 5 >= row.height * 4 && row.next + width <= side);
            if let Some(row) = row {
                let left = row.next;
                row.next += width + 1;
                return Some((left, row.top));
            }
            if width <= side && self.bottom + height <= side {
                let top = self.bottom;
                self.rows.push(Row {
                    top,
                    height,
                    next: width + 1,
                });
                self.bottom += height + 1;
                return Some((0, top));
            }
            if side * 2 > self.most {
                return None;
            }
            self.grow();
        }
    }

    /// Makes the image twice as wide and high; what it holds stays in its place.
    fn grow(&mut self) {
        let side = self.side as usize;
        let mut larger = vec![0; side * side * 4];
        for (from, to) in self.pixels.chunks_exact(side).zip(larger.chunks_exact_mut(side * 2)) {
            for (from, to) in from.iter().zip(to) {
                *to = *from;
            }
        }
        self.pixels = larger;
        self.side *= 2;
        self.fresh = Some(self.all());
    }
}

fn shown(tile: Tile, spot: &Spot) -> Shown {
    Shown {
        area: tile.area,
        corner: (spot.pixel.0 + tile.offset.0, spot.pixel.1 + tile.offset.1),
        own_colors: tile.own_colors,
    }
}

/// The part of a pixel that a point lies at, in steps fine enough to tell apart the places at
/// which platforms draw glyphs differently.
fn part_of_pixel(spot: &Spot) -> u64 {
    let step = |at: f64, pixel: i32| {
        ((at * spot.ratio - f64::from(pixel)) * 4096.0)
            .round()
            .clamp(0.0, 4096.0) as u64
    };
    (step(spot.place.0, spot.pixel.0) << 13) | step(spot.place.1, spot.pixel.1)
}

/// The smallest part of a raster that holds every pixel that shows, if any does, and whether one
/// of them has a color of its own rather than white.
pub(crate) fn used(raster: &Raster) -> Option<(Area, bool)> {
    let mut found: Option<Area> = None;
    let mut colored = false;
    let lines = raster.pixels.chunks_exact(raster.width.max(1) as usize);
    for (line, top) in lines.zip(0..) {
        for (pixel, left) in line.iter().zip(0..) {
            if *pixel != 0 {
                let here = Area {
                    left,
                    top,
                    width: 1,
                    height: 1,
                };
                found = Some(found.map_or(here, |found| found.united(here)));
                let [_, red, green, blue] = pixel.to_be_bytes();
                colored |= red != green || green != blue;
            }
        }
    }
    found.map(|found| (found, colored))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Random;

    const INK: u32 = 0x8080_8080;

    /// A raster of `width` by `height` pixels that all show, one line and column within nothing,
    /// whose first shows two pixels to the right of the one that holds the point.
    fn block(width: u32, height: u32, ink: u32) -> Raster {
        let mut pixels = vec![0; ((width + 2) * (height + 2)) as usize];
        for y in 1..=height {
            for x in 1..=width {
                pixels[(y * (width + 2) + x) as usize] = ink;
            }
        }
        Raster {
            left: 1,
            top: -10,
            width: width + 2,
            pixels,
            own_colors: false,
        }
    }

    fn pixel(atlas: &Atlas, x: u32, y: u32) -> u32 {
        atlas.pixels()[(y * atlas.side() + x) as usize]
    }

    fn holds(atlas: &Atlas, area: Area, ink: u32) -> bool {
        (area.top..area.top + area.height)
            .all(|y| (area.left..area.left + area.width).all(|x| pixel(atlas, x, y) == ink))
    }

    #[test]
    fn a_glyph_is_drawn_once_for_each_place_within_a_pixel() {
        let mut atlas = Atlas::default();
        atlas.begin(2.0, 4096);
        let mut drawn = Vec::new();
        let mut show = |atlas: &mut Atlas, key, glyph, place| {
            atlas
                .glyph(key, glyph, place, |spot| {
                    drawn.push((key, glyph, spot.pixel));
                    block(6, 8, INK)
                })
                .unwrap()
        };
        let first = show(&mut atlas, 1, 65, (3.25, 10.0));
        // From the pixel that holds the point, 6 and 20, by the raster and what was cut off.
        assert_eq!((first.corner, first.area.width, first.area.height), ((8, 11), 6, 8));
        let again = show(&mut atlas, 1, 65, (7.25, 30.0));
        assert_eq!((again.area, again.corner), (first.area, (16, 51)));
        // At another place within the pixel, in another font, or another glyph.
        for (key, glyph, place) in [
            (1, 65, (3.0, 10.0)),
            (1, 65, (3.25, 10.25)),
            (2, 65, (3.25, 10.0)),
            (1, 66, (3.25, 10.0)),
        ] {
            let other = show(&mut atlas, key, glyph, place);
            assert_ne!(other.area, first.area, "{key} {glyph} {place:?}");
        }
        assert_eq!(drawn.len(), 5);
        assert_eq!(drawn[0], (1, 65, (6, 20)));
    }

    #[test]
    fn a_tile_holds_only_the_pixels_that_show() {
        let mut atlas = Atlas::default();
        let shown = atlas.glyph(1, 1, (0.0, 0.0), |_| block(3, 5, INK)).unwrap();
        assert_eq!((shown.area.width, shown.area.height, shown.corner), (3, 5, (2, -9)));
        assert!(holds(&atlas, shown.area, INK) && !shown.own_colors);
        // A space has none, and is not drawn again either.
        let mut drawn = 0;
        for _ in 0..2 {
            let space = atlas.glyph(1, 2, (0.0, 0.0), |_| {
                drawn += 1;
                block(0, 0, 0)
            });
            assert!(space.unwrap().area.is_empty());
        }
        assert_eq!(drawn, 1);
        assert!(
            atlas
                .glyph(1, 3, (0.0, 0.0), |_| Raster::default())
                .unwrap()
                .area
                .is_empty()
        );
    }

    #[test]
    fn colors_of_a_glyph_stay() {
        let mut atlas = Atlas::default();
        let mut own = |glyph, ink, own_colors| {
            let raster = Raster {
                own_colors,
                ..block(2, 2, ink)
            };
            atlas.glyph(1, glyph, (0.0, 0.0), |_| raster).unwrap().own_colors
        };
        assert!(!own(1, 0xffff_ffff, false));
        // White in a font of colors, and a color in one that did not tell.
        assert!(own(2, 0xffff_ffff, true));
        for (glyph, ink) in [(3, 0xffff_0000), (4, 0xffff_ff00), (5, 0xff00_00ff)] {
            assert!(own(glyph, ink, false), "{ink:x}");
        }
    }

    #[test]
    fn only_what_changed_is_fresh() {
        let mut atlas = Atlas::default();
        assert_eq!(atlas.take_fresh(), Some(atlas.all()));
        assert_eq!(atlas.take_fresh(), None);
        let mut areas = Vec::new();
        for (glyph, height) in [(1, 8), (2, 20)] {
            areas.push(
                atlas
                    .glyph(1, glyph, (0.0, 0.0), |_| block(5, height, INK))
                    .unwrap()
                    .area,
            );
        }
        assert_eq!(atlas.take_fresh(), Some(areas[0].united(areas[1])));
        atlas.glyph(1, 1, (0.0, 0.0), |_| unreachable!("it is there"));
        assert_eq!(atlas.take_fresh(), None);
    }

    #[test]
    fn tiles_of_any_size_keep_their_pixels_while_the_image_grows() {
        let mut random = Random::new(5);
        let mut atlas = Atlas::default();
        let mut tiles = Vec::new();
        for glyph in 0..3000_u32 {
            let (width, height) = (1 + random.below(40) as u32, 1 + random.below(40) as u32);
            // A grey of its own, or nearly.
            let grey = 1 + glyph % 255;
            let ink = u32::from_be_bytes([255, grey as u8, grey as u8, grey as u8]);
            let shown = atlas
                .glyph(1, glyph, (0.0, 0.0), |_| block(width, height, ink))
                .unwrap();
            assert_eq!((shown.area.width, shown.area.height), (width, height));
            tiles.push((shown.area, ink));
        }
        assert!(atlas.side() > Atlas::START && atlas.generation() == 1);
        assert_eq!(atlas.pixels().len(), (atlas.side() * atlas.side()) as usize);
        assert_eq!(atlas.take_fresh(), Some(atlas.all()));
        for (area, ink) in &tiles {
            assert!(holds(&atlas, *area, *ink), "{area:?}");
        }
        // With a pixel between them, so that none reaches into another at its edge.
        let apart = |one: &Area, other: &Area| {
            one.left + one.width < other.left
                || other.left + other.width < one.left
                || one.top + one.height < other.top
                || other.top + other.height < one.top
        };
        for (number, (one, _)) in tiles.iter().enumerate() {
            for (other, _) in tiles.iter().skip(number + 1) {
                assert!(apart(one, other), "{one:?} {other:?}");
            }
        }
        // Nothing beside the tiles either, which would show at their edges.
        let shown = atlas.pixels().iter().filter(|pixel| **pixel != 0).count();
        let covered: u32 = tiles.iter().map(|(area, _)| area.width * area.height).sum();
        assert_eq!(shown, covered as usize + 4);
        assert!(
            holds(
                &atlas,
                Area {
                    left: 0,
                    top: 0,
                    width: 2,
                    height: 2
                },
                u32::MAX
            ),
            "the white block"
        );
    }

    #[test]
    fn a_full_image_starts_again_with_the_next_frame() {
        let mut atlas = Atlas::default();
        atlas.begin(1.0, 1024);
        let show = |atlas: &mut Atlas, glyph| atlas.glyph(1, glyph, (0.0, 0.0), |_| block(200, 200, INK));
        let fitting = (0..100).take_while(|glyph| show(&mut atlas, *glyph).is_some()).count();
        assert!((20..=25).contains(&fitting), "{fitting}");
        assert_eq!((atlas.side(), atlas.generation()), (1024, 1));
        assert!(show(&mut atlas, 0).is_some(), "what it holds still shows");
        atlas.begin(1.0, 1024);
        assert_eq!((atlas.side(), atlas.generation()), (512, 2));
        assert_eq!(atlas.take_fresh(), Some(atlas.all()));
        let mut drawn = false;
        atlas.glyph(1, 0, (0.0, 0.0), |_| {
            drawn = true;
            block(1, 1, INK)
        });
        assert!(drawn, "it holds nothing of before");
    }

    #[test]
    fn another_ratio_starts_the_image_again() {
        let mut atlas = Atlas::default();
        atlas.begin(1.0, 4096);
        assert_eq!(atlas.generation(), 1);
        atlas.begin(1.25, 4096);
        atlas.begin(1.25, 4096);
        assert_eq!(atlas.generation(), 2);
        let mut seen = None;
        atlas.glyph(1, 1, (3.0, -1.0), |spot| {
            seen = Some(spot);
            Raster::default()
        });
        let spot = seen.unwrap();
        assert_eq!((spot.pixel, spot.ratio), ((3, -2), 1.25));
    }

    #[test]
    fn a_text_is_drawn_once_and_ever_new_ones_do_not_pile_up() {
        let mut atlas = Atlas::default();
        let mut drawn = 0;
        let mut show = |atlas: &mut Atlas, key, text: &str, place| {
            atlas
                .text(key, text, place, |_| {
                    drawn += 1;
                    Raster::default()
                })
                .unwrap();
            drawn
        };
        assert_eq!(show(&mut atlas, 1, "a", (0.0, 0.0)), 1);
        assert_eq!(show(&mut atlas, 1, "a", (4.0, 2.0)), 1);
        assert_eq!(show(&mut atlas, 1, "b", (0.0, 0.0)), 2);
        assert_eq!(show(&mut atlas, 2, "a", (0.0, 0.0)), 3);
        assert_eq!(show(&mut atlas, 1, "a", (0.5, 0.0)), 4);
        for number in 0..2 * Atlas::MOST_TEXTS {
            show(&mut atlas, 1, &number.to_string(), (0.0, 0.0));
        }
        let kept: usize = atlas.texts.values().map(HashMap::len).sum();
        assert!(kept <= Atlas::MOST_TEXTS && kept == atlas.text_count, "{kept}");
    }
}
