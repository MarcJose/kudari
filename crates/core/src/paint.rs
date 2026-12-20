// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Texts and plates as images, for a platform whose library draws only single glyphs: what a font
//! has no glyph for, and the badge.

use alacritty_terminal::vte::ansi::Rgb;

use crate::atlas::{Area, Raster, Spot};
use crate::badge::{Plate, Sign};
use crate::fonts::{Piece, Source};

/// Red, green, blue and alpha from 0 to 1.
pub type Ink = [f32; 4];

const WHITE: Ink = [1.0; 4];

/// The color `rgb` with `alpha`.
#[must_use]
pub fn ink(rgb: Rgb, alpha: u8) -> Ink {
    [rgb.r, rgb.g, rgb.b, alpha].map(|channel| f32::from(channel) / 255.0)
}

/// An image in the making.
pub struct Canvas {
    width: usize,
    /// With the alpha multiplied in.
    pixels: Vec<Ink>,
}

impl Canvas {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width as usize,
            pixels: vec![[0.0; 4]; width as usize * height as usize],
        }
    }

    /// Lays a color, with its alpha multiplied in, over a pixel; those outside do not matter.
    fn blend(&mut self, x: i32, y: i32, over: Ink) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if x >= self.width {
            return;
        }
        if let Some(pixel) = self.pixels.get_mut(y * self.width + x) {
            let [.., alpha] = over;
            for (under, over) in pixel.iter_mut().zip(over) {
                *under = over + *under * (1.0 - alpha);
            }
        }
    }

    /// Draws an image with its corner at `left`, `top`, in the color `ink`. Of one with colors of
    /// its own, only the alpha of `ink` counts.
    pub fn add(&mut self, image: &Raster, (left, top): (i32, i32), ink: Ink) {
        let [red, green, blue, alpha] = ink;
        let tint = if image.own_colors {
            [alpha; 4]
        } else {
            [red * alpha, green * alpha, blue * alpha, alpha]
        };
        for (y, line) in (top..).zip(image.pixels.chunks_exact(image.width.max(1) as usize)) {
            for (x, pixel) in (left..).zip(line).filter(|(_, pixel)| **pixel != 0) {
                let [alpha, red, green, blue] = pixel.to_be_bytes();
                let mut over = [red, green, blue, alpha].map(|channel| f32::from(channel) / 255.0);
                for (channel, tint) in over.iter_mut().zip(tint) {
                    *channel *= tint;
                }
                self.blend(x, y, over);
            }
        }
    }

    /// Draws a plate with round corners. The canvas holds `room` of the surface, in pixels of the
    /// device, of which each of the interface has `ratio`.
    pub fn plate(&mut self, plate: &Plate, room: Area, ratio: f64, color: Rgb) {
        let [red, green, blue, alpha] = ink(color, plate.alpha);
        for y in 0..room.height as i32 {
            for x in 0..room.width as i32 {
                let middle = |at: i32, start: u32| f64::from(at) + f64::from(start) + 0.5;
                let alpha = alpha * cover(plate, (middle(x, room.left), middle(y, room.top)), ratio);
                self.blend(x, y, [red * alpha, green * alpha, blue * alpha, alpha]);
            }
        }
    }

    /// As [`Raster`] has them.
    #[must_use]
    pub fn pixels(&self) -> Vec<u32> {
        let byte = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as u8;
        self.pixels
            .iter()
            .map(|[red, green, blue, alpha]| u32::from_be_bytes([byte(*alpha), byte(*red), byte(*green), byte(*blue)]))
            .collect()
    }
}

/// How much of the pixel with its middle at `x`, `y` the plate covers.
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

/// Puts images one over the other, each with the color it gets. Where none has colors, the image is
/// white on nothing.
#[must_use]
pub fn joined(images: &[(Raster, Option<Ink>)]) -> Raster {
    let images = || {
        images
            .iter()
            .filter(|(image, _)| !image.pixels.is_empty() && image.width > 0)
    };
    let height = |image: &Raster| (image.pixels.len() / image.width.max(1) as usize) as i32;
    let edge = |of: fn(&Raster) -> i32| images().map(move |(image, _)| of(image));
    let (Some(left), Some(top), Some(right), Some(bottom)) = (
        edge(|image| image.left).min(),
        edge(|image| image.top).min(),
        edge(|image| image.left + image.width as i32).max(),
        images().map(|(image, _)| image.top + height(image)).max(),
    ) else {
        return Raster::default();
    };
    let width = (right - left) as u32;
    let mut canvas = Canvas::new(width, (bottom - top) as u32);
    for (image, color) in images() {
        canvas.add(image, (image.left - left, image.top - top), color.unwrap_or(WHITE));
    }
    Raster {
        left,
        top,
        width,
        pixels: canvas.pixels(),
        own_colors: images().any(|(image, color)| image.own_colors || color.is_some()),
    }
}

/// Draws a text that `source` laid out, with its start on the baseline at `spot`.
pub fn text<S: Source + ?Sized>(source: &S, pieces: &[Piece<S::Font>], spot: Spot) -> Raster {
    let mut images = Vec::new();
    for piece in pieces {
        for (glyph, (x, y)) in &piece.glyphs {
            let place = (spot.place.0 + x, spot.place.1 + y);
            let own = at(place, spot.ratio);
            let mut image = source.raster(&piece.font, *glyph, own);
            image.left += own.pixel.0 - spot.pixel.0;
            image.top += own.pixel.1 - spot.pixel.1;
            images.push((image, None));
        }
    }
    joined(&images)
}

/// Draws a badge for [`crate::badge::Letters::draw`]: the text of `sign` as `source` laid it out,
/// with its baseline `ascent` pixels of the interface below its top.
pub fn sign<S: Source + ?Sized>(
    source: &S,
    pieces: &[Piece<S::Font>],
    ascent: f64,
    sign: &Sign,
    room: Area,
    ratio: f64,
) -> Vec<u32> {
    let mut canvas = Canvas::new(room.width, room.height);
    if let Some(plate) = &sign.plate {
        canvas.plate(plate, room, ratio, sign.ink);
    }
    let spot = at((sign.place.x, sign.place.y + ascent), ratio);
    let image = text(source, pieces, spot);
    let corner = (
        spot.pixel.0 + image.left - room.left as i32,
        spot.pixel.1 + image.top - room.top as i32,
    );
    canvas.add(&image, corner, ink(sign.ink, sign.alpha));
    canvas.pixels()
}

/// The spot of a point in pixels of the interface.
fn at(place: (f64, f64), ratio: f64) -> Spot {
    let pixel = |length: f64| (length * ratio).floor() as i32;
    Spot {
        place,
        pixel: (pixel(place.0), pixel(place.1)),
        ratio,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::badge::{Lettering, Size};
    use crate::fonts::Face;
    use crate::render::Rect;

    /// Glyphs two pixels wide and one high right above the baseline; that with the number 1 is red.
    struct Dashes;

    impl Source for Dashes {
        type Font = ();

        fn font(&self, _: Face) -> Option<()> {
            Some(())
        }

        fn glyph(&self, (): &(), _: char) -> Option<u32> {
            Some(0)
        }

        /// Each character stands 3 pixels after the one before; `r` is red.
        fn shape(&self, _: Face, text: &str) -> Vec<Piece<()>> {
            let glyph = |(index, character)| (u32::from(character == 'r'), (3.0 * index as f64, 0.0));
            vec![Piece {
                font: (),
                glyphs: text.chars().enumerate().map(glyph).collect(),
            }]
        }

        fn same(&self, (): &(), (): &()) -> bool {
            true
        }

        fn corrects(&self, (): &(), _: f64) -> bool {
            false
        }

        fn raster(&self, (): &(), glyph: u32, _: Spot) -> Raster {
            Raster {
                left: 0,
                top: -1,
                width: 2,
                pixels: vec![if glyph == 1 { 0xffff_0000 } else { u32::MAX }; 2],
                own_colors: glyph == 1,
            }
        }
    }

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

    #[test]
    fn a_text_without_glyphs_comes_from_those_of_the_fonts_that_fall_in() {
        let spot = Spot {
            place: (10.25, 20.0),
            pixel: (10, 20),
            ratio: 1.0,
        };
        let white = Dashes.raster_text(Face::Regular, "ab", spot);
        assert_eq!((white.left, white.top, white.width), (0, -1, 5));
        let on = u32::MAX;
        assert_eq!(white.pixels, [on, on, 0, on, on]);
        assert!(!white.own_colors);
        // The letters stand twice as far apart on twice the pixels.
        let double = Spot {
            pixel: (20, 40),
            ratio: 2.0,
            ..spot
        };
        let wide = Dashes.raster_text(Face::Regular, "ab", double);
        assert_eq!(wide.pixels, [on, on, 0, 0, 0, 0, on, on]);
        // One with colors keeps them, and the others stay white.
        let colored = Dashes.raster_text(Face::Regular, "ra", spot);
        assert_eq!(colored.pixels, [0xffff_0000, 0xffff_0000, 0, on, on]);
        assert!(colored.own_colors);
        assert_eq!(Dashes.raster_text(Face::Regular, "", spot), Raster::default());
    }

    #[test]
    fn layers_lie_over_each_other_in_their_colors() {
        let dash = |left| Raster {
            left,
            top: 0,
            width: 2,
            pixels: vec![u32::MAX; 2],
            own_colors: false,
        };
        let joined = joined(&[
            (dash(0), Some([1.0, 0.0, 0.0, 1.0])),
            (dash(1), Some([0.0, 0.0, 1.0, 0.5])),
        ]);
        assert_eq!(joined.pixels, [0xffff_0000, 0xff80_0080, 0x8000_0080]);
        assert!(joined.own_colors);
    }

    #[test]
    fn a_badge_has_its_color_and_stays_in_its_room() {
        let mut badge = Sign::new(
            &crate::badge::tests::Blocks::default(),
            0,
            &crate::badge::tests::badge(),
            "ab",
            200.0,
            18.0,
        )
        .unwrap();
        badge.lettering = Lettering {
            family: String::new(),
            size: Size::Pixels(2),
            terminal_font: 0,
        };
        badge.place = Rect {
            x: 10.0,
            y: 5.0,
            width: 5.0,
            height: 2.0,
        };
        (badge.ink, badge.alpha) = (RED, 128);
        let room = Area {
            left: 9,
            top: 5,
            width: 5,
            height: 2,
        };
        let pieces = Dashes.shape(Face::Regular, "ab");
        let pixels = sign(&Dashes, &pieces, 2.0, &badge, room, 1.0);
        // The line above the baseline at 7; the last pixel of the second letter lies outside.
        let half = 0x8080_0000;
        assert_eq!(pixels, [0, 0, 0, 0, 0, 0, half, half, 0, half]);
        // A plate shows between the letters and lets them cover it.
        badge.alpha = 255;
        badge.plate = Some(Plate {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            radius: 0.0,
            alpha: 51,
        });
        let pixels = sign(&Dashes, &pieces, 2.0, &badge, room, 1.0);
        let (plate, letter) = (0x3333_0000, 0xffff_0000);
        assert_eq!(pixels[..5], [plate; 5]);
        assert_eq!(pixels[5..], [plate, letter, letter, plate, letter]);
    }

    #[test]
    fn a_plate_has_round_corners() {
        let plate = Plate {
            rect: Rect {
                x: 10.0,
                y: 10.0,
                width: 40.0,
                height: 20.0,
            },
            radius: 6.0,
            alpha: 255,
        };
        let at = |x, y, ratio| cover(&plate, (x, y), ratio);
        assert!(at(30.5, 20.5, 1.0) > 0.99, "the middle");
        assert!(at(30.5, 10.5, 1.0) > 0.99, "an edge");
        assert!(at(10.5, 10.5, 1.0) < 0.01, "a corner");
        assert!(at(9.5, 20.5, 1.0) < 0.01, "outside");
        assert!(at(98.5, 40.5, 2.0) > 0.99, "with twice the pixels");
    }
}
