// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The fonts of a terminal: which glyphs draw a text, from its own fonts or from those that
//! fall in for what they lack, and how large a cell is. A platform gives its fonts as a
//! [`Source`], which only makes and asks them; [`Fonts`] decides the rest and keeps
//! what it found, as asking a platform costs more than a frame of a typed key.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::atlas::{Atlas, Raster, Shown, Spot};
use crate::render::FontStyle;

/// The fonts that the user chose for a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    /// The font for emoji, if the user set one.
    Emoji,
}

impl Face {
    /// Every one of them.
    pub const ALL: [Self; 5] = [Self::Regular, Self::Bold, Self::Italic, Self::BoldItalic, Self::Emoji];
}

/// The measures of a font, in pixels of the interface, as its platform gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    /// The width of an M, which is that of all characters in a font for terminals.
    pub advance: f64,
    /// From the top of a line to its bottom.
    pub height: f64,
    /// From the top of a line to its baseline.
    pub ascent: f64,
}

/// The glyphs that a text takes from one font.
pub struct Piece<F> {
    pub font: F,
    /// Each glyph with its place from the point on the baseline where the text starts. 0 is
    /// the glyph of what the font lacks.
    pub glyphs: Vec<(u32, (f64, f64))>,
}

/// The fonts of a platform for one terminal.
pub trait Source {
    /// A font that tells its glyphs and draws them.
    type Font;

    /// The font of `face`; none for [`Face::Emoji`] where the user set none.
    fn font(&self, face: Face) -> Option<Self::Font>;

    /// The glyph of `character` in `font`, if it has one.
    fn glyph(&self, font: &Self::Font, character: char) -> Option<u32>;

    /// Lays `text` out on one line in the font of `face`, with the fonts that the platform
    /// takes for what that font lacks.
    fn shape(&self, face: Face, text: &str) -> Vec<Piece<Self::Font>>;

    /// Whether two fonts are the same, so that their glyphs can be drawn together.
    fn same(&self, one: &Self::Font, other: &Self::Font) -> bool;

    /// Whether the painters of the platform correct the brightness of text in `font`, at `ratio`
    /// pixels of the device for each of the interface: they mix it with an opaque color behind
    /// it in linear light. Text on the graphics card then does the same.
    fn corrects(&self, font: &Self::Font, ratio: f64) -> bool;

    /// Draws `glyph` of `font` with its point at `spot`.
    fn raster(&self, font: &Self::Font, glyph: u32, spot: Spot) -> Raster;

    /// Draws `text`, which has no glyphs, in the font of `face` from `spot` on.
    fn raster_text(&self, face: Face, text: &str, spot: Spot) -> Raster {
        crate::paint::text(self, &self.shape(face, text), spot)
    }
}

/// The size of a cell and where its text stands, in pixels of the interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub width: f64,
    pub height: f64,
    /// From the top of the cell to the baseline of its text.
    pub ascent: f64,
}

impl Cell {
    /// A cell for a font, with `spacing` pixels more between the lines. It takes whole pixels
    /// of the device, of which each pixel of the interface has `pixel_ratio`, also at a scale
    /// such as 125 %: every cell then starts on a pixel, and the lines of tables are as wide in
    /// each.
    #[must_use]
    pub fn new(font: Measures, spacing: f64, pixel_ratio: f64) -> Self {
        let ratio = pixel_ratio.max(0.25);
        let whole = |length: f64| (length * ratio).round();
        Self {
            width: whole(font.advance).max(1.0) / ratio,
            height: whole(font.height.round() + spacing).max(1.0) / ratio,
            ascent: whole(font.ascent) / ratio,
        }
    }
}

/// A font among those of a [`Fonts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontId {
    Own(Face),
    /// One that falls in for what those of the terminal lack, by its number.
    Fallback(usize),
}

impl FontId {
    /// Its number among those of a [`Fonts`].
    #[must_use]
    pub fn number(self) -> u64 {
        let number = match self {
            Self::Own(face) => face as usize,
            Self::Fallback(number) => Face::ALL.len() + number,
        };
        number as u64
    }
}

/// A glyph of a text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub font: FontId,
    pub glyph: u32,
    /// From the point on the baseline where the text starts.
    pub place: (f64, f64),
}

/// The fonts of a terminal with what was looked up in them.
pub struct Fonts<S: Source> {
    source: S,
    id: u64,
    regular: Own<S::Font>,
    bold: Own<S::Font>,
    italic: Own<S::Font>,
    bold_italic: Own<S::Font>,
    emoji: Own<S::Font>,
    /// The glyphs of the characters beyond ASCII, [`MISSING`] where the font has none.
    other: HashMap<(Face, char), u32>,
    /// The fonts that fall in for what those of the terminal lack, as for CJK or emoji.
    fallback: Vec<S::Font>,
}

/// A font of the terminal.
struct Own<F> {
    /// Made on first use.
    font: OnceCell<Option<F>>,
    /// The glyph of each ASCII character, [`UNKNOWN`] until looked up, and [`MISSING`] where the
    /// font has none.
    ascii: [u32; 128],
    /// The texts that are no single glyph of the font, laid out once, or nothing where the
    /// platform has no glyphs for them.
    shaped: HashMap<String, Option<Vec<Placed>>>,
}

impl<F> Default for Own<F> {
    fn default() -> Self {
        Self {
            font: OnceCell::new(),
            ascii: [UNKNOWN; 128],
            shaped: HashMap::new(),
        }
    }
}

/// A glyph that was not looked up yet.
const UNKNOWN: u32 = u32::MAX;
/// What a font has for characters that it lacks.
const MISSING: u32 = 0;

impl<S: Source> Fonts<S> {
    /// No more glyphs beyond ASCII are kept, nor texts: a program that shows ever new ones must
    /// not let them grow for good.
    const MOST_OTHER: usize = 65_536;
    const MOST_SHAPED: usize = 16_384;

    pub fn new(source: S) -> Self {
        /// The fonts made so far.
        static MADE: AtomicU64 = AtomicU64::new(0);
        Self {
            source,
            id: MADE.fetch_add(1, Ordering::Relaxed),
            regular: Own::default(),
            bold: Own::default(),
            italic: Own::default(),
            bold_italic: Own::default(),
            emoji: Own::default(),
            other: HashMap::new(),
            fallback: Vec::new(),
        }
    }

    pub fn source(&self) -> &S {
        &self.source
    }

    /// The font that draws a text of `style`: an emoji in that for emoji, if the user set one.
    pub fn face(&self, style: FontStyle) -> Face {
        if style.emoji && self.made(Face::Emoji).is_some() {
            return Face::Emoji;
        }
        match (style.bold, style.italic) {
            (false, false) => Face::Regular,
            (true, false) => Face::Bold,
            (false, true) => Face::Italic,
            (true, true) => Face::BoldItalic,
        }
    }

    /// Gives `put` the glyphs of `text`: that of a single character of the font at once,
    /// anything else as laid out once, with the fonts that fall in. False where the platform has
    /// no glyphs for it, and has to draw it as a text.
    pub fn glyphs(&mut self, face: Face, text: &str, mut put: impl FnMut(Placed)) -> bool {
        if let Some(glyph) = self.single(face, text) {
            put(Placed {
                font: FontId::Own(face),
                glyph,
                place: (0.0, 0.0),
            });
            return true;
        }
        if !self.own(face).shaped.contains_key(text) {
            let shaped = self.shape(face, text);
            if Face::ALL.iter().map(|face| self.own(*face).shaped.len()).sum::<usize>() >= Self::MOST_SHAPED {
                for face in Face::ALL {
                    self.own_mut(face).shaped.clear();
                }
            }
            self.own_mut(face).shaped.insert(text.to_owned(), shaped);
        }
        let Some(Some(glyphs)) = self.own(face).shaped.get(text) else {
            return false;
        };
        glyphs.iter().copied().for_each(put);
        true
    }

    /// The font that a glyph names, made now if it was not needed before.
    pub fn font(&self, font: FontId) -> Option<&S::Font> {
        match font {
            FontId::Own(face) => self.made(face),
            FontId::Fallback(number) => self.fallback.get(number),
        }
    }

    /// Where `glyph` of `font` shows at `place`, from the `atlas`; nothing where that is full.
    pub fn tile(&self, atlas: &mut Atlas, font: FontId, glyph: u32, place: (f64, f64)) -> Option<Shown> {
        atlas.glyph(self.key(font), glyph, place, |spot| {
            self.font(font)
                .map_or_else(Raster::default, |font| self.source.raster(font, glyph, spot))
        })
    }

    /// As [`Self::tile`], for a text that [`Self::glyphs`] left to the platform.
    pub fn text_tile(&self, atlas: &mut Atlas, face: Face, text: &str, place: (f64, f64)) -> Option<Shown> {
        atlas.text(self.key(FontId::Own(face)), text, place, |spot| {
            self.source.raster_text(face, text, spot)
        })
    }

    /// Tells a font apart from all others, also from those of other [`Fonts`], for what an
    /// interface keeps of its glyphs.
    #[must_use]
    pub fn key(&self, font: FontId) -> u64 {
        (self.id << 16) | (font.number() & 0xffff)
    }

    fn own(&self, face: Face) -> &Own<S::Font> {
        match face {
            Face::Regular => &self.regular,
            Face::Bold => &self.bold,
            Face::Italic => &self.italic,
            Face::BoldItalic => &self.bold_italic,
            Face::Emoji => &self.emoji,
        }
    }

    fn own_mut(&mut self, face: Face) -> &mut Own<S::Font> {
        match face {
            Face::Regular => &mut self.regular,
            Face::Bold => &mut self.bold,
            Face::Italic => &mut self.italic,
            Face::BoldItalic => &mut self.bold_italic,
            Face::Emoji => &mut self.emoji,
        }
    }

    /// The font of `face`, made now if it was not yet.
    fn made(&self, face: Face) -> Option<&S::Font> {
        self.own(face).font.get_or_init(|| self.source.font(face)).as_ref()
    }

    /// The glyph of `text` where it is one character that the font of `face` has.
    fn single(&mut self, face: Face, text: &str) -> Option<u32> {
        let mut characters = text.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return None;
        };
        let ascii = self.own(face).ascii.get(character as usize).copied();
        let known = ascii.or_else(|| self.other.get(&(face, character)).copied());
        let glyph = if let Some(known) = known.filter(|glyph| *glyph != UNKNOWN) {
            known
        } else {
            let glyph = self.source.glyph(self.made(face)?, character).unwrap_or(MISSING);
            if let Some(known) = self.own_mut(face).ascii.get_mut(character as usize) {
                *known = glyph;
            } else {
                if self.other.len() >= Self::MOST_OTHER {
                    self.other.clear();
                }
                self.other.insert((face, character), glyph);
            }
            glyph
        };
        Some(glyph).filter(|glyph| *glyph != MISSING)
    }

    /// The glyphs of `text` as laid out, unless the platform gives none or one is missing.
    fn shape(&mut self, face: Face, text: &str) -> Option<Vec<Placed>> {
        let mut placed = Vec::new();
        for piece in self.source.shape(face, text) {
            let font = self.id_of(piece.font);
            for (glyph, place) in piece.glyphs {
                if glyph == MISSING {
                    return None;
                }
                placed.push(Placed { font, glyph, place });
            }
        }
        Some(placed).filter(|placed| !placed.is_empty())
    }

    /// The number of a font among those of the terminal and those that fall in, adding it.
    fn id_of(&mut self, font: S::Font) -> FontId {
        let own = Face::ALL.into_iter().map(|face| (FontId::Own(face), self.made(face)));
        let fallback = self
            .fallback
            .iter()
            .enumerate()
            .map(|(number, font)| (FontId::Fallback(number), Some(font)));
        let known = own
            .chain(fallback)
            .find(|(_, known)| known.is_some_and(|known| self.source.same(known, &font)))
            .map(|(id, _)| id);
        known.unwrap_or_else(|| {
            self.fallback.push(font);
            FontId::Fallback(self.fallback.len() - 1)
        })
    }
}

/// What was made last for a few keys, the latest first: the terminals of a window can differ
/// in their font or its size.
pub struct Recent<K, V> {
    latest: Option<(K, V)>,
    older: Vec<(K, V)>,
    most: usize,
}

impl<K: PartialEq, V> Recent<K, V> {
    /// Keeps the last `most`, and always the latest.
    #[must_use]
    pub const fn new(most: usize) -> Self {
        Self {
            latest: None,
            older: Vec::new(),
            most,
        }
    }

    /// What was made for `key`, or else what `make` makes for it now.
    pub fn get(&mut self, key: K, make: impl FnOnce(&K) -> V) -> &mut V {
        let wanted = match self.latest.take() {
            Some(latest) if latest.0 == key => latest,
            latest => {
                let found = self.older.iter().position(|(known, _)| *known == key);
                let found = found.map(|found| self.older.remove(found));
                self.older.splice(0..0, latest);
                self.older.truncate(self.most.saturating_sub(1));
                found.unwrap_or_else(|| {
                    let made = make(&key);
                    (key, made)
                })
            }
        };
        &mut self.latest.insert(wanted).1
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A platform whose fonts are names. Each has the letters, `han` falls in for characters
    /// from U+4E00 on, and nothing has those of the private use area.
    #[derive(Default)]
    struct Names {
        emoji: bool,
        asked: RefCell<Vec<String>>,
    }

    impl Names {
        fn note(&self, what: String) {
            self.asked.borrow_mut().push(what);
        }
    }

    impl Source for Names {
        type Font = String;

        fn font(&self, face: Face) -> Option<String> {
            self.note(format!("font {face:?}"));
            (face != Face::Emoji || self.emoji).then(|| format!("{face:?}"))
        }

        fn glyph(&self, font: &String, character: char) -> Option<u32> {
            self.note(format!("glyph {font} {character}"));
            (character < '\u{300}').then_some(character.into())
        }

        fn shape(&self, face: Face, text: &str) -> Vec<Piece<String>> {
            self.note(format!("shape {face:?} {text}"));
            text.chars()
                .enumerate()
                .filter(|(_, character)| *character != '\u{200b}')
                .map(|(at, character)| {
                    let font = if character < '\u{4e00}' {
                        format!("{face:?}")
                    } else {
                        "han".to_string()
                    };
                    let glyph = if ('\u{e000}'..'\u{f900}').contains(&character) {
                        0
                    } else {
                        character.into()
                    };
                    Piece {
                        font,
                        glyphs: vec![(glyph, (at as f64, -1.0))],
                    }
                })
                .collect()
        }

        fn same(&self, one: &String, other: &String) -> bool {
            one == other
        }

        fn corrects(&self, _: &String, _: f64) -> bool {
            false
        }

        fn raster(&self, font: &String, glyph: u32, spot: Spot) -> Raster {
            self.note(format!("raster {font} {glyph} {:?}", spot.pixel));
            Raster::default()
        }

        fn raster_text(&self, face: Face, text: &str, spot: Spot) -> Raster {
            self.note(format!("raster {face:?} {text} {:?}", spot.pixel));
            Raster::default()
        }
    }

    /// The name of the font and the glyph of each of `text`, with its place.
    fn glyphs(fonts: &mut Fonts<Names>, face: Face, text: &str) -> Option<Vec<(String, u32, f64)>> {
        let mut found = Vec::new();
        fonts.glyphs(face, text, |placed| found.push(placed)).then(|| {
            found
                .into_iter()
                .map(|placed| (fonts.font(placed.font).cloned().unwrap(), placed.glyph, placed.place.0))
                .collect()
        })
    }

    fn asked(fonts: &Fonts<Names>) -> Vec<String> {
        fonts.source().asked.take()
    }

    #[test]
    fn a_character_of_the_font_is_looked_up_once() {
        let mut fonts = Fonts::new(Names::default());
        for character in ["a", "é"] {
            let code = character.chars().next().unwrap().into();
            for _ in 0..2 {
                assert_eq!(
                    glyphs(&mut fonts, Face::Bold, character),
                    Some(vec![("Bold".to_string(), code, 0.0)])
                );
            }
        }
        assert_eq!(asked(&fonts), ["font Bold", "glyph Bold a", "glyph Bold é"]);
        // Each font has glyphs of its own.
        glyphs(&mut fonts, Face::Italic, "a");
        assert_eq!(asked(&fonts), ["font Italic", "glyph Italic a"]);
    }

    #[test]
    fn what_the_font_lacks_is_laid_out_once_with_the_fonts_that_fall_in() {
        let mut fonts = Fonts::new(Names::default());
        let han = |text: &str| Some(vec![("han".to_string(), text.chars().next().unwrap().into(), 0.0)]);
        assert_eq!(glyphs(&mut fonts, Face::Regular, "日"), han("日"));
        asked(&fonts);
        assert_eq!(glyphs(&mut fonts, Face::Regular, "日"), han("日"));
        assert!(asked(&fonts).is_empty());
        // Another text and another face take the same font.
        assert_eq!(glyphs(&mut fonts, Face::Regular, "本"), han("本"));
        assert_eq!(glyphs(&mut fonts, Face::Bold, "日"), han("日"));
        assert_eq!(fonts.fallback, ["han"]);
        // The glyphs of a text come from several fonts, also from that of the terminal itself.
        assert_eq!(
            glyphs(&mut fonts, Face::Bold, "e\u{301}日"),
            Some(vec![
                ("Bold".to_string(), 'e'.into(), 0.0),
                ("Bold".to_string(), 0x301, 1.0),
                ("han".to_string(), '日'.into(), 2.0)
            ])
        );
        assert_eq!(fonts.fallback, ["han"]);
    }

    #[test]
    fn a_text_without_glyphs_is_left_to_the_platform() {
        let mut fonts = Fonts::new(Names::default());
        // One that no font has, also beside one that has glyphs, and one that gives none.
        for text in ["\u{e000}", "日\u{e000}", "\u{200b}\u{200b}"] {
            assert_eq!(glyphs(&mut fonts, Face::Regular, text), None, "{text:?}");
            asked(&fonts);
            assert_eq!(glyphs(&mut fonts, Face::Regular, text), None, "{text:?}");
            assert!(asked(&fonts).is_empty(), "{text:?} is not asked again");
        }
    }

    #[test]
    fn the_platform_draws_what_the_atlas_lacks() {
        let mut fonts = Fonts::new(Names::default());
        let mut atlas = Atlas::default();
        let mut found = Vec::new();
        assert!(fonts.glyphs(Face::Regular, "日", |placed| found.push(placed)));
        asked(&fonts);
        for x in [1.0, 2.0] {
            assert!(
                fonts
                    .tile(&mut atlas, found[0].font, found[0].glyph, (x, 3.0))
                    .is_some()
            );
            assert!(fonts.text_tile(&mut atlas, Face::Bold, "\u{e000}", (x, 3.0)).is_some());
        }
        assert_eq!(
            asked(&fonts),
            ["raster han 26085 (1, 3)", "raster Bold \u{e000} (1, 3)"]
        );
    }

    #[test]
    fn an_emoji_takes_the_font_for_emoji_only_where_one_is_set() {
        let style = |bold, italic, emoji| FontStyle { bold, italic, emoji };
        let without = Fonts::new(Names::default());
        let with = Fonts::new(Names {
            emoji: true,
            ..Names::default()
        });
        for (style, plain, emoji) in [
            (style(false, false, false), Face::Regular, Face::Regular),
            (style(true, false, false), Face::Bold, Face::Bold),
            (style(false, true, false), Face::Italic, Face::Italic),
            (style(true, true, false), Face::BoldItalic, Face::BoldItalic),
            (style(false, false, true), Face::Regular, Face::Emoji),
            (style(true, false, true), Face::Bold, Face::Emoji),
        ] {
            assert_eq!((without.face(style), with.face(style)), (plain, emoji), "{style:?}");
        }
    }

    #[test]
    fn each_font_has_a_key_of_its_own() {
        let mut keys = std::collections::HashSet::new();
        for _ in 0..2 {
            let mut fonts = Fonts::new(Names::default());
            let mut found = Vec::new();
            assert!(fonts.glyphs(Face::Regular, "日", |placed| found.push(placed.font)));
            assert!(keys.insert(fonts.key(found[0])));
            for face in Face::ALL {
                assert!(keys.insert(fonts.key(FontId::Own(face))), "{face:?}");
            }
        }
    }

    #[test]
    fn ever_new_characters_and_texts_do_not_pile_up() {
        let mut fonts = Fonts::new(Names::default());
        for character in '\u{10000}'..'\u{22000}' {
            for face in [Face::Regular, Face::Bold] {
                fonts.glyphs(face, character.encode_utf8(&mut [0; 4]), |_| ());
            }
        }
        assert!(fonts.other.len() <= Fonts::<Names>::MOST_OTHER, "{}", fonts.other.len());
        let shaped: usize = Face::ALL.iter().map(|face| fonts.own(*face).shaped.len()).sum();
        assert!(shaped <= Fonts::<Names>::MOST_SHAPED, "{shaped}");
    }

    #[test]
    fn a_cell_takes_whole_pixels_of_the_device() {
        let font = Measures {
            advance: 8.43,
            height: 18.6,
            ascent: 14.3,
        };
        let cell = |width, height, ascent| Cell { width, height, ascent };
        assert_eq!(Cell::new(font, 0.0, 1.0), cell(8.0, 19.0, 14.0));
        assert_eq!(Cell::new(font, 3.0, 1.0), cell(8.0, 22.0, 14.0));
        // 10.54, 23.75 and 17.88 pixels of the device.
        assert_eq!(Cell::new(font, 0.0, 1.25), cell(11.0 / 1.25, 24.0 / 1.25, 18.0 / 1.25));
        assert_eq!(Cell::new(font, 0.0, 2.0), cell(8.5, 19.0, 14.5));
        // Never nothing, with lines closer than they are high.
        let nothing = Measures { advance: 0.0, ..font };
        let least = Cell::new(nothing, -50.0, 2.0);
        assert_eq!((least.width, least.height), (0.5, 0.5));
    }

    #[test]
    fn the_last_few_are_kept() {
        let mut recent = Recent::new(2);
        let mut made = Vec::new();
        for key in ["a", "b", "a", "c", "a", "b"] {
            assert_eq!(
                *recent.get(key, |key| {
                    made.push(*key);
                    key.to_uppercase()
                }),
                key.to_uppercase()
            );
        }
        assert_eq!(made, ["a", "b", "c", "b"]);
    }
}
