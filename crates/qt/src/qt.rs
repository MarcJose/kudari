// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Access to the C++ layer in `cpp/qtbridge.cpp`: what the front ends need of Qt itself.

#![allow(
    clippy::must_use_candidate,
    reason = "cxx-qt generates public functions without these attributes"
)]

use crate::atlas::{RkAtlas, rk_lend_atlas, rk_new_atlas, rk_take_atlas};

#[cxx_qt::bridge]
pub mod ffi {
    /// What `QPainter` drew for a glyph or a text; see `kudari_core::atlas::Raster`.
    struct RkRaster {
        left: i32,
        top: i32,
        width: i32,
        pixels: Vec<u32>,
        own_colors: bool,
    }

    /// A part of the atlas of glyphs, in its pixels.
    struct RkArea {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    }

    /// A glyph or a text of a frame on the graphics card.
    struct RkTile {
        /// In the atlas.
        source: RkArea,
        /// The pixel of the device where its corner goes.
        x: i32,
        y: i32,
        own_colors: bool,
        /// Whether its brightness is corrected, for which `behind` has the color under it, as
        /// `0xffRRGGBB`.
        corrected: bool,
        behind: u32,
    }

    extern "Rust" {
        /// The glyphs of a terminal in one image; see `atlas.rs`.
        type RkAtlas;
        fn rk_new_atlas() -> Box<RkAtlas>;
        /// Holds the atlas for the frame that this thread collects from now on.
        fn rk_lend_atlas(atlas: Box<RkAtlas>);
        /// Gives it back after the frame.
        fn rk_take_atlas() -> Box<RkAtlas>;
        fn begin(self: &mut RkAtlas, ratio: f64, most: i32);
        fn side(self: &RkAtlas) -> i32;
        fn generation(self: &RkAtlas) -> u64;
        fn pixels(self: &RkAtlas) -> &[u32];
        fn take_fresh(self: &mut RkAtlas, all: bool) -> RkArea;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qpainter.h");
        type QPainter = cxx_qt_lib::QPainter;
        include!("cxx-qt-lib/qfont.h");
        type QFont = cxx_qt_lib::QFont;
        include!("cxx-qt-lib/qcolor.h");
        type QColor = cxx_qt_lib::QColor;
        include!("cxx-qt-lib/qpointf.h");
        type QPointF = cxx_qt_lib::QPointF;
        include!("cxx-qt-lib/qrectf.h");
        type QRectF = cxx_qt_lib::QRectF;
        include!(<QtGui/QRawFont>);
        /// A font that turns characters into glyphs without the text layout of `QPainter`.
        type QRawFont;
        include!("qtbridge.h");
        /// A text laid out once: the glyphs it takes from each font, the fallback fonts that
        /// have what the font lacks among them.
        type RkShaped;
    }

    unsafe extern "C++" {
        include!("qtbridge.h");
        /// Draws the badge into the top right corner of a terminal.
        #[allow(clippy::too_many_arguments)]
        fn rk_draw_badge(
            painter: Pin<&mut QPainter>,
            width: f64,
            text: &QString,
            color: &QString,
            family: &QString,
            size: i32,
            text_only: bool,
            transparency: i32,
            terminal_font: &QFont,
            cell_height: i32,
        );
        fn rk_font_rendering(font: &mut QFont, anti_alias: bool, hinting: bool);
        /// For the GUI test: paints each terminal that shows anew, and saves what the window
        /// shows in its place; nothing without the test hooks.
        fn rk_test_paint_terminals(path: &QString);
        /// The font as a painter draws with it on what has `dpi` dots per inch.
        fn rk_raw_font(font: &QFont, dpi: i32) -> UniquePtr<QRawFont>;
        /// The width of an M in `font` on the screen, its height and its ascent.
        fn rk_font_measures(font: &QFont) -> [f64; 3];
        /// The dots per inch of what `painter` paints on, which a font is made for.
        fn rk_painter_dpi(painter: &QPainter) -> i32;
        /// The glyph of `character` in `font`, or 0 when the font has none.
        fn rk_glyph_index(font: &QRawFont, character: u32) -> u32;
        /// Lays `text` out in `font` as `QPainter::drawText` would on what has `dpi` dots per
        /// inch, with the fonts that fall in for what `font` lacks.
        fn rk_shape(font: &QFont, dpi: i32, text: &QString) -> UniquePtr<RkShaped>;
        /// How many runs of glyphs, each in one font, the text took.
        fn rk_shaped_runs(shaped: &RkShaped) -> usize;
        /// The font of a run.
        fn rk_shaped_font(shaped: &RkShaped, run: usize) -> UniquePtr<QRawFont>;
        /// The glyphs of a run, and their places from the point on the baseline where the
        /// text starts, as x and y.
        fn rk_shaped_glyphs(shaped: &RkShaped, run: usize) -> Vec<u32>;
        fn rk_shaped_places(shaped: &RkShaped, run: usize) -> Vec<f64>;
        /// Whether two fonts are the same, so that their glyphs can be drawn together.
        fn rk_same_raw_font(one: &QRawFont, other: &QRawFont) -> bool;
        /// Draws each glyph with its point on the baseline, all in one color.
        fn rk_draw_glyphs(
            painter: Pin<&mut QPainter>,
            font: &QRawFont,
            color: &QColor,
            glyphs: &[u32],
            positions: &[QPointF],
        );
        /// Draws `text` from a point on the baseline that need not be on a whole pixel.
        fn rk_draw_text(painter: Pin<&mut QPainter>, position: &QPointF, text: &QString);
        /// Lets the painter draw only within `band`, cleared to transparent first if `clear`.
        fn rk_painter_band(painter: Pin<&mut QPainter>, band: &QRectF, clear: bool);
        /// Lets the painter draw everywhere again.
        fn rk_painter_unclip(painter: Pin<&mut QPainter>);
        /// Takes a fill for the graphics card while a frame is drawn there, in a color as
        /// `0xAARRGGBB`, as the colors of the others; false otherwise, and the painter has to
        /// fill it.
        fn rk_collect_fill(rect: &QRectF, argb: u32) -> bool;
        /// Whether a frame for the graphics card is collected now.
        fn rk_collecting() -> bool;
        /// The frame collected now is a whole one: it builds the pieces of every line.
        fn rk_collect_whole();
        /// What is collected from now on goes to the piece `part` of the line `line`: what
        /// lies under its glyphs (0), its glyphs (1) or what lies over them (2); nowhere for a
        /// line below 0.
        fn rk_collect_line(line: i32, part: u8);
        /// Draws a glyph with its point at `place`, which lies in the pixel `x`, `y` of a device
        /// with `ratio` pixels for each logical one, as `rk_draw_glyphs` draws it into a frame.
        fn rk_raster_glyph(font: &QRawFont, glyph: u32, place: &QPointF, x: i32, y: i32, ratio: f64) -> RkRaster;
        /// As `rk_raster_glyph`, for a text as `rk_draw_text` draws it.
        fn rk_raster_text(font: &QFont, text: &QString, place: &QPointF, x: i32, y: i32, ratio: f64) -> RkRaster;
        /// Whether the frame collected now corrects the brightness of text in `font`.
        fn rk_corrects_text(font: &QRawFont) -> bool;
        /// Takes glyphs and texts in a color as `0xAARRGGBB` into the frame collected now.
        fn rk_collect_tiles(argb: u32, tiles: &[RkTile]);
        /// The frame collected now lacks something, and has to be painted instead.
        fn rk_collect_fail();
        fn rk_font_family(font: &mut QFont, family: &QString);
        /// A color from `#rgb` notation or a name as `#rrggbb`, or an empty string.
        fn rk_color_from_text(text: &QString) -> QString;
        fn rk_clipboard_set(text: &QString, selection: bool);
        fn rk_clipboard_get(selection: bool) -> QString;
        fn rk_clipboard_set_rich(text: &QString, html: &QString);
        /// Whether a window of the application, such as a menu or dialog, has the focus.
        fn rk_application_has_focus() -> bool;
        fn rk_system_fonts_json() -> QString;
        fn rk_fixed_fonts() -> QString;
        /// Asks without blocking for a file to save to; the answer arrives in
        /// `qt_file_chosen` with the same `purpose`.
        fn rk_ask_save_file(terminal: i32, purpose: i32, suggestion: &QString);
        /// Prints after the print dialog, which does not block.
        fn rk_print_text(text: &QString);
        /// Asks without blocking for the scrollback size of a terminal; the answer arrives in
        /// `qt_history_lines_chosen`.
        /// Asks for the lines of history of `terminal`, telling the memory they take at
        /// `line_bytes` a line, with `%1` in `estimate` for it.
        #[allow(clippy::too_many_arguments)]
        fn rk_ask_history_lines(
            terminal: i32,
            current: i32,
            title: &QString,
            label: &QString,
            line_bytes: f64,
            estimate: &QString,
            ok: &QString,
            cancel: &QString,
        );

        /// The names of the screens, separated by commas.
        fn rk_screen_names() -> QString;
        /// The screen under the mouse pointer, if Qt knows where it is.
        fn rk_pointer_screen() -> QString;
        fn rk_primary_screen() -> QString;
        /// `width,height` of what the task bars leave free on a screen.
        fn rk_screen_available_size(name: &QString) -> QString;
        /// The colors of `theme::parse_palette`, from the palette of Qt.
        fn rk_palette_colors() -> QString;
        /// Opens a link or a file with what the system has for it. The caller checks it with
        /// `links::may_open` first.
        fn rk_open_url_with_qt(url: &QString);
        /// The languages of the user, the preferred first, separated by commas.
        fn rk_ui_languages() -> QString;
        /// Has each window of Qt Quick give up its scene graph and graphics once it has been
        /// hidden for as long as [`release_graphics_after`] says; for the front ends, after
        /// they loaded their windows.
        fn rk_release_when_hidden();
        /// How long a hidden window keeps its graphics, in milliseconds; 0 for ever.
        fn rk_release_after(milliseconds: i32);
        /// A key with modifiers, as from a key event of QML, in the portable text of Qt.
        fn rk_key_sequence_text(key: i32, modifiers: i32) -> QString;
        /// The key of a key event without the modifiers that change what it types, from the
        /// layout of the keyboard: `Qt::Key_7` for Ctrl+Shift+7 on a German keyboard, which
        /// Qt names `Qt::Key_Slash`. The key itself where the platform cannot tell.
        fn rk_base_key(key: i32, modifiers: i32, scan_code: i32, text: &QString) -> i32;
        /// A sequence in portable text as the user's language names its keys.
        fn rk_native_key_sequence(portable: &QString) -> QString;
    }

    extern "Rust" {
        fn qt_dialog_active(active: bool);
        fn qt_history_lines_chosen(terminal: i32, lines: i32);
        fn qt_file_chosen(terminal: i32, purpose: i32, path: &QString);
    }
}

pub use ffi::*;

/// Lets a hidden window give up its scene graph, its graphics and the images of its
/// terminals after `seconds`, from the setting, or never for 0; `KUDARI_RELEASE_HIDDEN_MS`
/// says otherwise in milliseconds, as to measure it. Showing it soon after costs nothing,
/// while a window hidden for long gives back its memory on the graphics card; the first frame
/// after builds them again, which takes some milliseconds more.
pub fn release_graphics_after(seconds: i32) {
    let after = std::env::var("KUDARI_RELEASE_HIDDEN_MS")
        .ok()
        .and_then(|milliseconds| milliseconds.parse::<i32>().ok())
        .filter(|milliseconds| *milliseconds >= 0)
        .unwrap_or_else(|| seconds.saturating_mul(1000));
    rk_release_after(after);
}

/// Shorthand for building a `QString`.
#[must_use]
pub fn qs(text: &str) -> QString {
    QString::from(text)
}

fn qt_dialog_active(active: bool) {
    if active {
        crate::controller::dialog_opened();
    } else {
        crate::controller::dialog_finished();
    }
}

/// Queued: the dialog closes from within the event loop of Qt.
fn qt_history_lines_chosen(terminal: i32, lines: i32) {
    crate::controller::queue(move |controller| controller.history_lines_chosen(terminal, lines));
}

/// Queued: the dialog closes from within the event loop of Qt.
fn qt_file_chosen(terminal: i32, purpose: i32, path: &QString) {
    let path = std::path::PathBuf::from(path.to_string());
    crate::controller::queue(move |controller| controller.file_chosen(terminal, purpose, path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_keeps_the_keys_of_the_number_pad_that_are_its_own() {
        const CONTROL: i32 = 0x0400_0000;
        const KEYPAD: i32 = 0x2000_0000;
        let text = |key: i32, modifiers: i32| rk_key_sequence_text(key, modifiers).to_string();
        // Its digits and keys for arithmetic are keys of their own.
        assert_eq!(text(0x35, CONTROL | KEYPAD), "Ctrl+Num+5");
        assert_eq!(text(0x2a, CONTROL | KEYPAD), "Ctrl+Num+*");
        assert_eq!(text(0x2c, CONTROL | KEYPAD), "Ctrl+Num+,");
        assert_eq!(text(0x35, CONTROL), "Ctrl+5");
        // Home where `Num Lock` is off is the same key as elsewhere.
        assert_eq!(text(0x0100_0010, CONTROL | KEYPAD), "Ctrl+Home");
    }
}
