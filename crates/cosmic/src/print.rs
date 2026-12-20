// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The output of a terminal as the pages of a PDF, which the portal prints.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic::iced::advanced::graphics::text::cosmic_text::{Buffer, Font as Loaded, Metrics, Shaping, Wrap, fontdb};
use krilla::Document;
use krilla::color::rgb;
use krilla::geom::Point;
use krilla::page::PageSettings;
use krilla::paint::Fill;
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use kudari_core::fonts::Face;
use kudari_freedesktop::Paper;

use crate::fonts::{attrs, system};

/// The size of the text and the height of a line, in points.
const SIZE: f32 = 10.0;
const LINE: f32 = 12.0;
/// The least margin, in millimeters. The number of the page is in the lower one.
const MARGIN: f64 = 15.0;

fn points(millimeters: f64) -> f32 {
    (millimeters * 72.0 / 25.4) as f32
}

/// Glyphs of one font in a row.
struct Part {
    font: (fontdb::ID, u16),
    x: f32,
    glyphs: Vec<KrillaGlyph>,
}

/// A line of a page.
struct Row<'a> {
    /// The line of the terminal that it is from, which can be longer.
    text: &'a str,
    parts: Vec<Part>,
    /// How far it reaches.
    width: f32,
}

/// Lays out one line of the terminal, which takes as many on the paper as it needs.
fn rows<'a>(text: &'a str, family: &str, width: f32) -> Vec<Row<'a>> {
    system(|system| {
        let mut buffer = Buffer::new(system, Metrics::new(SIZE, LINE));
        // As in a terminal, a line breaks wherever it is full.
        buffer.set_wrap(Wrap::Glyph);
        buffer.set_size(Some(width), None);
        buffer.set_text(text, &attrs(family, Face::Regular), Shaping::Advanced, None);
        buffer.shape_until_scroll(system, false);
        let rows = buffer.layout_runs().map(|run| {
            let mut parts: Vec<Part> = Vec::new();
            for glyph in run.glyphs {
                let font = (glyph.font_id, glyph.font_weight.0);
                let drawn = KrillaGlyph::new(
                    GlyphId::new(glyph.glyph_id.into()),
                    glyph.w / SIZE,
                    glyph.x_offset,
                    glyph.y_offset,
                    0.0,
                    glyph.start..glyph.end,
                    None,
                );
                match parts.last_mut() {
                    Some(part) if part.font == font => part.glyphs.push(drawn),
                    _ => parts.push(Part {
                        font,
                        x: glyph.x,
                        glyphs: vec![drawn],
                    }),
                }
            }
            Row {
                text,
                parts,
                width: run.line_w,
            }
        });
        rows.collect()
    })
}

/// The fonts that the pages have so far.
#[derive(Default)]
struct Fonts(HashMap<(fontdb::ID, u16), Option<Font>>);

impl Fonts {
    fn get(&mut self, (id, weight): (fontdb::ID, u16)) -> Option<Font> {
        let load = || {
            system(|system| {
                let index = system.db().face(id)?.index;
                let font: Arc<Loaded> = system.get_font(id, fontdb::Weight(weight))?;
                let axes = [(Tag::new(b"wght"), f32::from(weight))];
                Font::new_variable(font.data().to_vec().into(), index, &axes)
            })
        };
        self.0.entry((id, weight)).or_insert_with(load).clone()
    }

    /// Draws a line from `x` on, with its baseline at `y`.
    fn draw(&mut self, surface: &mut Surface<'_>, row: &Row<'_>, (x, y): (f32, f32)) {
        for part in &row.parts {
            if let Some(font) = self.get(part.font) {
                let start = Point::from_xy(x + part.x, y);
                surface.draw_glyphs(start, &part.glyphs, font, row.text, SIZE, false);
            }
        }
    }
}

/// The pages with `text` in the font `family`. Nothing if they cannot be drawn.
pub fn pages(text: &str, family: &str, paper: &Paper) -> Option<Vec<u8>> {
    let (width, height) = (points(paper.width), points(paper.height));
    let [top, right, bottom, left] = paper.margins.map(|margin| points(margin.max(MARGIN)));
    let inner = (width - left - right).max(SIZE);
    let fitting = (((height - top - bottom) / LINE) as usize).max(1);
    // The screen below the prompt is empty.
    let lines = text.trim_end().split('\n');
    let mut rows_left = lines.flat_map(|line| rows(line, family, inner)).peekable();
    let mut fonts = Fonts::default();
    let mut document = Document::new();
    let mut number = 0;
    while rows_left.peek().is_some() {
        number += 1;
        let mut page = document.start_page_with(PageSettings::from_wh(width, height)?);
        let mut surface = page.surface();
        surface.set_fill(Some(Fill {
            paint: rgb::Color::black().into(),
            ..Fill::default()
        }));
        for (index, row) in rows_left.by_ref().take(fitting).enumerate() {
            fonts.draw(&mut surface, &row, (left, top + index as f32 * LINE + SIZE));
        }
        let number = number.to_string();
        for row in rows(&number, family, inner) {
            let place = (width - right - row.width, height - bottom + 2.0 * LINE);
            fonts.draw(&mut surface, &row, place);
        }
        surface.finish();
        page.finish();
    }
    match document.finish() {
        Ok(pages) => Some(pages),
        Err(error) => {
            eprintln!("kudari: the pages could not be drawn: {error:?}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "No such font";

    /// How many pages there are.
    fn count(text: &str, paper: &Paper) -> usize {
        let pdf = pages(text, FAMILY, paper).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        let pdf = String::from_utf8_lossy(&pdf).into_owned();
        let count = pdf.split("/Count ").nth(1).unwrap();
        let end = count.find(|digit: char| !digit.is_ascii_digit()).unwrap();
        count[..end].parse().unwrap()
    }

    #[test]
    fn long_outputs_go_on_at_the_next_page() {
        let paper = Paper::default();
        let lines = |count: usize| "line\n".repeat(count);
        assert_eq!(count("", &paper), 1);
        // 267 mm of A4 are 756 points, or 63 lines.
        assert_eq!(
            count(&lines(63), &paper),
            1,
            "nor one more for the end of the last line"
        );
        assert_eq!(count(&lines(64), &paper), 2);
        let small = Paper {
            height: 100.0,
            margins: [20.0, 0.0, 30.0, 0.0],
            ..paper
        };
        assert_eq!(count(&lines(11), &small), 1);
        assert_eq!(count(&lines(12), &small), 2);
        let tiny = Paper {
            width: 1.0,
            height: 1.0,
            margins: [9.0; 4],
        };
        assert_eq!(count("ab", &tiny), 2, "it ends, however small the paper is");
    }

    #[test]
    fn a_full_line_goes_on_in_the_next_one() {
        let text = "a b ".repeat(100);
        let broken = rows(&text, FAMILY, 300.0);
        assert!(broken.len() > 1);
        let glyphs = broken.iter().flat_map(|row| &row.parts).flat_map(|part| &part.glyphs);
        let glyphs: Vec<_> = glyphs.map(|glyph| glyph.text_range.clone()).collect();
        assert_eq!(glyphs.len(), 400, "nothing is lost where it breaks");
        assert!(glyphs.windows(2).all(|pair| pair[0].end == pair[1].start));
        assert_eq!(rows("", FAMILY, 300.0).len(), 1, "an empty line stays");
        // A blank may hang over the edge, where it shows nothing. Where one does depends on the font.
        for width in 280..320 {
            let width = width as f32;
            for row in rows(&text, FAMILY, width) {
                let glyphs = row.parts.iter().flat_map(|part| &part.glyphs).rev();
                let blanks = glyphs.take_while(|glyph| text[glyph.text_range.clone()].trim().is_empty());
                let shown = row.width - blanks.map(|glyph| glyph.x_advance * SIZE).sum::<f32>();
                assert!(shown <= width, "{shown} of {width}");
            }
        }
    }
}
