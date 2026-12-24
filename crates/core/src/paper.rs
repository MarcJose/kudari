// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The pages for the output of a terminal, where an interface draws them itself.

/// The size of the text and the height of a line, in points.
pub const SIZE: f32 = 10.0;
/// From one line of text to the next, in points.
pub const LINE: f32 = 12.0;
/// The least margin, in millimeters. The number of the page is in the lower one.
const MARGIN: f64 = 15.0;

/// The paper that the user chose, in millimeters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub width: f64,
    pub height: f64,
    /// What the printer leaves free at the top, the right, the bottom and the left.
    pub margins: [f64; 4],
}

impl Default for Paper {
    /// A4.
    fn default() -> Self {
        Self {
            width: 210.0,
            height: 297.0,
            margins: [0.0; 4],
        }
    }
}

/// Where everything goes on each page, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    /// The left end of the lines, and how wide they can be.
    pub left: f32,
    pub inner: f32,
    /// So many lines fit.
    pub lines: usize,
    top: f32,
    bottom: f32,
}

impl Paper {
    /// Where the text goes on this paper, in points.
    #[must_use]
    pub fn page(&self) -> Page {
        let points = |millimeters: f64| (millimeters * 72.0 / 25.4) as f32;
        let (width, height) = (points(self.width), points(self.height));
        let [top, right, bottom, left] = self.margins.map(|margin| points(margin.max(MARGIN)));
        Page {
            width,
            height,
            left,
            inner: (width - left - right).max(SIZE),
            lines: (((height - top - bottom) / LINE) as usize).max(1),
            top,
            bottom: height - bottom,
        }
    }
}

impl Page {
    /// The baseline of a line.
    #[must_use]
    pub fn baseline(&self, line: usize) -> f32 {
        self.top + line as f32 * LINE + SIZE
    }

    /// The left end and the baseline of the number of the page, which is so wide.
    #[must_use]
    pub fn number(&self, width: f32) -> (f32, f32) {
        (self.left + self.inner - width, self.bottom + 2.0 * LINE)
    }
}

/// The lines of a terminal that are worth paper: the screen below the prompt is empty.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_end().split('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_stay_within_the_margins() {
        let page = Paper::default().page();
        // 267 mm of A4 are 756 points.
        assert_eq!(page.lines, 63);
        assert!(page.baseline(0) > 42.0 && page.baseline(62) < page.height - 42.0);
        let (left, bottom) = page.number(10.0);
        assert!((left + 10.0 - (page.width - page.left)).abs() < 0.01);
        assert!(bottom > page.baseline(62) && bottom < page.height);
        // Those of the printer count where they are larger.
        let small = Paper {
            height: 100.0,
            margins: [20.0, 0.0, 30.0, 0.0],
            ..Paper::default()
        };
        assert_eq!(small.page().lines, 11);
        let tiny = Paper {
            width: 1.0,
            height: 1.0,
            margins: [9.0; 4],
        };
        assert_eq!(
            (tiny.page().lines, tiny.page().inner),
            (1, SIZE),
            "something always fits"
        );
    }

    #[test]
    fn what_is_empty_below_the_prompt_takes_no_paper() {
        assert_eq!(lines("a\n\nb  \n\n \n").collect::<Vec<_>>(), ["a", "", "b"]);
        assert_eq!(lines("").count(), 1);
    }
}
