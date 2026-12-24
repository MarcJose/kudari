// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The badge of a terminal: a short text in large letters in its top right corner, behind the
//! text of the terminal. A [`Sign`] tells everything that shows; a platform only measures and
//! draws its text, see [`Letters`]. On the graphics card it is an image of its own over the
//! background, drawn again only when the sign is another one; [`crate::quads`] keeps that.

use alacritty_terminal::vte::ansi::Rgb;

use crate::atlas::{Area, Raster, used};
use crate::colors::parse_color;
use crate::options::Badge;
use crate::render::Rect;

/// The ink of a badge whose color nobody understands.
const GRAY: Rgb = Rgb { r: 160, g: 160, b: 164 };

/// How large the letters of a badge are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Points(i32),
    /// Pixels of the interface.
    Pixels(i32),
}

/// The font of a badge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lettering {
    /// Empty for that of the terminal.
    pub family: String,
    pub size: Size,
    /// Tells the font of the terminal apart from others, as [`crate::fonts::Fonts::key`].
    pub terminal_font: u64,
}

/// What lies behind the letters of a badge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plate {
    pub rect: Rect,
    /// That of its round corners.
    pub radius: f64,
    /// Its color is that of the letters, with this alpha.
    pub alpha: u8,
}

/// A badge as it shows, in pixels of the interface.
#[derive(Clone, Debug, PartialEq)]
pub struct Sign {
    pub text: String,
    pub lettering: Lettering,
    /// Where the text goes, to the right and the top of it.
    pub place: Rect,
    pub ink: Rgb,
    pub alpha: u8,
    pub plate: Option<Plate>,
    /// Between the badge and the edges of the terminal.
    margin: f64,
}

/// The fonts of a platform for a badge.
pub trait Letters {
    /// How wide and high `text` is.
    fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64);

    /// Draws what `sign` shows in `room`, a part of the terminal in pixels of the device, of which
    /// each pixel of the interface has `ratio`. Gives its pixels as [`Raster`] has them.
    fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32>;

    /// A color that is not written as `#rrggbb`, where the platform knows such, as by a name.
    fn color(&self, _text: &str) -> Option<Rgb> {
        None
    }
}

impl Sign {
    /// The badge with `text` in a terminal that is `width` wide, with lines that are `line` high;
    /// nothing without a text. Without a size of its own, its letters are two lines high.
    pub fn new(
        letters: &impl Letters,
        terminal_font: u64,
        badge: &Badge,
        text: &str,
        width: f64,
        line: f64,
    ) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let line = line as i32;
        let lettering = Lettering {
            family: badge.family.clone(),
            size: if badge.size > 0 {
                Size::Points(badge.size)
            } else {
                Size::Pixels((2 * line).max(1))
            },
            terminal_font,
        };
        let margin = f64::from(line) / 2.0;
        let (wide, high) = letters.size(&lettering, text);
        let place = Rect {
            x: width - margin - wide,
            y: margin,
            width: wide,
            height: high,
        };
        let alpha = badge.transparency.clamp(0, 255) as u8;
        let plate = (!badge.text_only).then_some(Plate {
            rect: Rect {
                x: place.x - margin / 2.0,
                y: place.y - margin / 4.0,
                width: wide + margin,
                height: high + margin / 2.0,
            },
            radius: margin / 2.0,
            alpha: alpha / 4,
        });
        Some(Self {
            text: text.to_owned(),
            lettering,
            place,
            ink: parse_color(&badge.color)
                .or_else(|| letters.color(&badge.color))
                .unwrap_or(GRAY),
            alpha,
            plate,
            margin,
        })
    }

    /// The part of the terminal that it can show in, in pixels of the device: up to the edges, and
    /// to the left with room for letters that reach out of their place.
    fn room(&self, ratio: f64) -> Area {
        let place = &self.place;
        let left = ((place.x - place.height - self.margin) * ratio).floor().max(0.0) as u32;
        let right = ((place.x + place.width + self.margin) * ratio).round().max(0.0) as u32;
        let bottom = ((place.y + place.height + self.margin) * ratio).round().max(0.0) as u32;
        Area {
            left,
            top: 0,
            width: right.saturating_sub(left),
            height: bottom,
        }
    }
}

/// The image of a badge, for the frames of its terminal until another one shows.
pub struct Image {
    sign: Sign,
    ratio: f64,
    /// Where it goes in the terminal, in pixels of the device; empty where nothing of it shows.
    pub area: Area,
    /// `0xAARRGGBB` with the alpha multiplied in, line by line, until the interface took them.
    pub pixels: Option<Vec<u32>>,
}

impl Image {
    /// Draws a sign for a screen with `ratio` pixels for each of the interface.
    pub fn new(letters: &impl Letters, sign: &Sign, ratio: f64) -> Self {
        let room = sign.room(ratio);
        let mut image = Self {
            sign: sign.clone(),
            ratio,
            area: Area::default(),
            pixels: None,
        };
        if room.is_empty() {
            return image;
        }
        let drawn = Raster {
            left: 0,
            top: 0,
            width: room.width,
            pixels: letters.draw(sign, room, ratio),
            own_colors: true,
        };
        if let Some((used, _)) = used(&drawn) {
            let lines = drawn.pixels.chunks_exact(room.width as usize);
            let lines = lines.skip(used.top as usize).take(used.height as usize);
            let pixels = lines.flat_map(|line| line.iter().skip(used.left as usize).take(used.width as usize));
            image.pixels = Some(pixels.copied().collect());
            image.area = Area {
                left: room.left + used.left,
                top: room.top + used.top,
                ..used
            };
        }
        image
    }

    /// Whether it is that of `sign` at `ratio` pixels of the device for each of the interface.
    #[must_use]
    pub fn shows(&self, sign: &Sign, ratio: f64) -> bool {
        self.ratio.to_bits() == ratio.to_bits() && self.sign == *sign
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use super::*;

    /// Letters that are 10 wide and 20 high, or as high as their size in points. They draw each
    /// pixel of their place and of the plate, and count how often.
    #[derive(Default)]
    pub(crate) struct Blocks {
        pub(crate) drawn: Cell<usize>,
        /// How far the letters reach out of their place to the left.
        pub(crate) reach: f64,
    }

    impl Letters for Blocks {
        fn size(&self, lettering: &Lettering, text: &str) -> (f64, f64) {
            let high = match lettering.size {
                Size::Points(points) => f64::from(points),
                Size::Pixels(pixels) => f64::from(pixels),
            };
            (10.0 * text.chars().count() as f64, high)
        }

        fn draw(&self, sign: &Sign, room: Area, ratio: f64) -> Vec<u32> {
            self.drawn.set(self.drawn.get() + 1);
            let holds = |rect: &Rect, x: f64, y: f64| {
                x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
            };
            let mut letters = sign.place;
            letters.x -= self.reach;
            letters.width += self.reach;
            (room.top..room.top + room.height)
                .flat_map(|y| (room.left..room.left + room.width).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let (x, y) = ((f64::from(x) + 0.5) / ratio, (f64::from(y) + 0.5) / ratio);
                    if holds(&letters, x, y) {
                        0xff00_0000 | u32::from(sign.alpha)
                    } else if sign.plate.is_some_and(|plate| holds(&plate.rect, x, y)) {
                        0x0100_0000
                    } else {
                        0
                    }
                })
                .collect()
        }

        fn color(&self, text: &str) -> Option<Rgb> {
            (text == "red").then_some(Rgb { r: 255, g: 0, b: 0 })
        }
    }

    pub(crate) fn badge() -> Badge {
        Badge {
            format: "%n".to_owned(),
            color: "#102030".to_owned(),
            family: String::new(),
            size: 0,
            text_only: true,
            transparency: 180,
        }
    }

    fn sign(badge: &Badge, text: &str) -> Option<Sign> {
        Sign::new(&Blocks::default(), 7, badge, text, 200.0, 18.75)
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn a_badge_stands_in_the_top_right_corner_two_lines_high() {
        assert_eq!(sign(&badge(), ""), None);
        let sign = sign(&badge(), "abc").unwrap();
        // Whole pixels of a line, of which half is the margin.
        assert_eq!(sign.place, rect(200.0 - 9.0 - 30.0, 9.0, 30.0, 36.0));
        assert_eq!(sign.lettering.size, Size::Pixels(36));
        assert_eq!(sign.lettering.terminal_font, 7);
        assert_eq!(
            (sign.ink, sign.alpha, sign.plate),
            (Rgb { r: 16, g: 32, b: 48 }, 180, None)
        );
    }

    #[test]
    fn a_badge_can_have_a_font_a_size_and_a_plate() {
        let badge = Badge {
            family: "Serif".to_owned(),
            size: 40,
            text_only: false,
            ..badge()
        };
        let sign = sign(&badge, "ab").unwrap();
        assert_eq!(
            (sign.lettering.family.as_str(), sign.lettering.size),
            ("Serif", Size::Points(40))
        );
        assert_eq!(sign.place, rect(171.0, 9.0, 20.0, 40.0));
        assert_eq!(
            sign.plate,
            Some(Plate {
                rect: rect(166.5, 6.75, 29.0, 44.5),
                radius: 4.5,
                alpha: 45,
            })
        );
    }

    #[test]
    fn the_color_of_a_badge_can_have_a_name() {
        for (color, expected) in [("red", Rgb { r: 255, g: 0, b: 0 }), ("nothing", GRAY), ("", GRAY)] {
            let badge = Badge {
                color: color.to_owned(),
                transparency: 300,
                ..badge()
            };
            let sign = sign(&badge, "a").unwrap();
            assert_eq!((sign.ink, sign.alpha), (expected, 255), "{color}");
        }
    }

    #[test]
    fn the_image_holds_only_the_pixels_that_show() {
        let letters = Blocks {
            reach: 4.0,
            ..Blocks::default()
        };
        let sign = sign(&badge(), "ab").unwrap();
        let image = Image::new(&letters, &sign, 2.0);
        // The place is 171, 9, 20, 36, and the letters reach out of it by 4.
        let area = Area {
            left: 334,
            top: 18,
            width: 48,
            height: 72,
        };
        assert_eq!(image.area, area);
        assert_eq!(image.pixels, Some(vec![0xff00_00b4; 48 * 72]));
        assert!(image.shows(&sign, 2.0));
        assert!(!image.shows(&sign, 1.0));
        let other = Sign {
            alpha: 1,
            ..sign.clone()
        };
        assert!(!image.shows(&other, 2.0));
    }

    #[test]
    fn a_badge_wider_than_the_terminal_is_cut_at_its_edge() {
        let sign = sign(&badge(), &"a".repeat(30)).unwrap();
        let image = Image::new(&Blocks::default(), &sign, 1.0);
        let area = Area {
            left: 0,
            top: 9,
            width: 191,
            height: 36,
        };
        assert_eq!(image.area, area);
        assert_eq!(image.pixels.map(|pixels| pixels.len()), Some(191 * 36));
    }

    #[test]
    fn a_badge_without_pixels_has_no_image() {
        let letters = Blocks::default();
        // Nothing but a place outside of a terminal that has no width.
        let outside = Sign::new(&letters, 7, &badge(), "a", -50.0, 18.0).unwrap();
        let image = Image::new(&letters, &outside, 1.0);
        assert!(image.area.is_empty() && image.pixels.is_none());
        assert_eq!(letters.drawn.get(), 0, "nothing to draw on");
    }
}
