// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Access to the C++ layer in `cpp/qtbridge.cpp`: what the front ends need of Qt itself.

#![allow(
    clippy::must_use_candidate,
    reason = "cxx-qt generates public functions without these attributes"
)]

use crate::quads::{RkQuads, rk_lend_quads, rk_new_quads, rk_take_quads};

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

    /// What shows of a badge beside its text, see `kudari_core::badge::Sign`: places with their left,
    /// top, width and height, and colors as `0xAARRGGBB`.
    struct RkSign {
        place: [f64; 4],
        ink: u32,
        /// Without a width where only the text shows.
        plate: [f64; 4],
        radius: f64,
        plate_color: u32,
    }

    extern "Rust" {
        /// The frames of a terminal as geometry, and the atlas of its glyphs; see `quads.rs` and
        /// `kudari_core::quads`, also for what these do. A layer is the index of one in
        /// `Layer::ALL`.
        type RkQuads;
        fn rk_new_quads() -> Box<RkQuads>;
        /// Holds the geometry for the frame that this thread paints from now on.
        fn rk_lend_quads(quads: Box<RkQuads>);
        /// Gives it back after the frame.
        fn rk_take_quads() -> Box<RkQuads>;
        fn begin(self: &mut RkQuads, ratio: f64, most: i32);
        fn keeps(self: &RkQuads) -> bool;
        fn whole(self: &mut RkQuads);
        fn is_whole(self: &RkQuads) -> bool;
        fn finish(self: &mut RkQuads) -> bool;
        fn clear(self: &mut RkQuads);
        fn bands(self: &RkQuads, layer: usize) -> usize;
        /// -1 where the band shows what it did.
        fn room(self: &RkQuads, layer: usize, band: usize, room: i32) -> i32;
        fn write(self: &mut RkQuads, layer: usize, band: usize, buffer: &mut [u32], anew: bool);
        /// How wide and high the atlas is.
        fn side(self: &RkQuads) -> i32;
        fn pixels(self: &RkQuads) -> &[u32];
        /// The part of the atlas that changed since the last call, or `all` of it.
        fn take_fresh(self: &mut RkQuads, all: bool) -> RkArea;
        /// Without a width where the frame has no badge.
        fn badge_area(self: &RkQuads) -> RkArea;
        /// Empty where the pixels are those of the last call.
        fn take_badge(self: &mut RkQuads) -> Vec<u32>;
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
        include!("cxx-qt-lib/qsizef.h");
        type QSizeF = cxx_qt_lib::QSizeF;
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
        /// The font of a badge: with a size in points, or else in pixels, and that of the terminal
        /// without a family.
        fn rk_badge_font(terminal_font: &QFont, family: &QString, points: i32, pixels: i32) -> QFont;
        fn rk_badge_size(font: &QFont, text: &QString) -> QSizeF;
        fn rk_draw_badge(painter: Pin<&mut QPainter>, font: &QFont, text: &QString, sign: &RkSign);
        /// The pixels of `room`, a part of the terminal in pixels of the device, as
        /// `rk_draw_badge` draws them into a frame.
        fn rk_raster_badge(font: &QFont, text: &QString, sign: &RkSign, room: &RkArea, ratio: f64) -> Vec<u32>;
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
        /// Draws each glyph with its point on the baseline, all in one color; `places` has the x
        /// and y of one after the other.
        fn rk_draw_glyphs(painter: Pin<&mut QPainter>, font: &QRawFont, color: &QColor, glyphs: &[u32], places: &[f64]);
        /// Draws `text` from a point on the baseline that need not be on a whole pixel.
        fn rk_draw_text(painter: Pin<&mut QPainter>, position: &QPointF, text: &QString);
        /// Lets the painter draw only within `band`, cleared to transparent first if `clear`.
        fn rk_painter_band(painter: Pin<&mut QPainter>, band: &QRectF, clear: bool);
        /// Lets the painter draw everywhere again.
        fn rk_painter_unclip(painter: Pin<&mut QPainter>);
        /// Draws a glyph with its point at `place`, which lies in the pixel `x`, `y` of a device
        /// with `ratio` pixels for each logical one, as `rk_draw_glyphs` draws it into a frame.
        fn rk_raster_glyph(font: &QRawFont, glyph: u32, place: &QPointF, x: i32, y: i32, ratio: f64) -> RkRaster;
        /// As `rk_raster_glyph`, for a text as `rk_draw_text` draws it.
        fn rk_raster_text(font: &QFont, text: &QString, place: &QPointF, x: i32, y: i32, ratio: f64) -> RkRaster;
        /// Whether `QPainter` corrects the brightness of text in `font` at `ratio` pixels of the
        /// device for a logical one.
        fn rk_corrects_text(font: &QRawFont, ratio: f64) -> bool;
        fn rk_font_family(font: &mut QFont, family: &QString);
        /// A color from `#rgb` notation or a name as `#rrggbb`, or an empty string.
        fn rk_color_from_text(text: &QString) -> QString;
        fn rk_clipboard_set(text: &QString, selection: bool);
        fn rk_clipboard_get(selection: bool) -> QString;
        fn rk_clipboard_set_rich(text: &QString, html: &QString);
        /// Whether a window of the application, such as a menu or dialog, has the focus.
        fn rk_application_has_focus() -> bool;
        fn rk_system_fonts_json() -> QString;
        /// Takes fonts of the desktop that Qt does not know of. An empty family, or one that is
        /// not installed, stands for the font of Qt.
        fn rk_set_system_fonts(general: &QString, points: f64, fixed: &QString, fixed_points: f64);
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
        /// By how much `QT_SCALE_FACTOR` and its like make the interface larger on a screen, over
        /// what the desktop does itself; on the first screen if there is none of that name.
        fn rk_screen_factor(name: &QString) -> f64;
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
