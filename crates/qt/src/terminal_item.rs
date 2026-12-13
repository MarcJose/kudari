// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! QML item that draws one terminal with `QPainter` and handles its input.

#![allow(
    clippy::must_use_candidate,
    clippy::missing_safety_doc,
    reason = "cxx-qt generates public functions without these attributes"
)]
// The bridge compares `f64` properties to notice changes; an exact compare is right there.
#![allow(clippy::float_cmp)]

use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::term::{Term, TermDamage, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler, Rgb};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QColor, QFont, QPen, QPoint, QPointF, QRectF, QSizeF, QString, QVariant};

use crate::colors;
use crate::frontend::frontend;
use crate::input::{Modifiers, prepare_paste, would_execute};
use crate::qt as kde;
use crate::qt_input;
use crate::render::{self, FontStyle, Paint};
use crate::services::Selection;
use crate::sessions::TerminalId;
use crate::stats;
use crate::terminal;
use crate::view::{self, Context, Effect, View};
use kudari_core::file_looks;
use kudari_core::new_output::NewOutput;
use kudari_core::screen_text::ScreenText;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qfont.h");
        type QFont = cxx_qt_lib::QFont;
        include!("cxx-qt-lib/qpainter.h");
        type QPainter = cxx_qt_lib::QPainter;
        include!("cxx-qt-lib/qsizef.h");
        type QSizeF = cxx_qt_lib::QSizeF;
        include!("cxx-qt-lib/qrectf.h");
        type QRectF = cxx_qt_lib::QRectF;
        include!("cxx-qt-lib/qpoint.h");
        type QPoint = cxx_qt_lib::QPoint;
        include!("cxx-qt-lib/qpointf.h");
        type QPointF = cxx_qt_lib::QPointF;
        include!("cxx-qt-lib/qcolor.h");
        type QColor = cxx_qt_lib::QColor;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qlist.h");
        type QList_QUrl = cxx_qt_lib::QList<cxx_qt_lib::QUrl>;
    }

    /// The queries this item answers; the other values of the Qt enum stay unnamed.
    #[namespace = "Qt"]
    #[repr(i32)]
    enum InputMethodQuery {
        ImEnabled = 1,
        ImCursorRectangle = 2,
    }

    #[namespace = "Qt"]
    unsafe extern "C++" {
        include!(<QtCore/qnamespace.h>);
        type InputMethodQuery;
    }

    unsafe extern "C++" {
        include!(<QtGui/QInputMethodEvent>);
        type QInputMethodEvent;
        include!("qtbridge.h");

        unsafe fn rk_enable_input_method(item: *mut TerminalItem);
        unsafe fn rk_input_commit_string(event: *const QInputMethodEvent) -> QString;
        unsafe fn rk_input_preedit_string(event: *const QInputMethodEvent) -> QString;
    }

    unsafe extern "C++" {
        include!("qtbridge.h");
        type RkImageItem;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[base = RkImageItem]
        #[qproperty(i32, terminal_id, cxx_name = "terminalId")]
        #[qproperty(QFont, term_font, cxx_name = "termFont")]
        #[qproperty(f64, cell_width, cxx_name = "cellWidth")]
        #[qproperty(f64, cell_height, cxx_name = "cellHeight")]
        #[qproperty(f64, ascent)]
        #[qproperty(bool, focused)]
        #[qproperty(bool, keyboard_enabled, cxx_name = "keyboardEnabled")]
        #[qproperty(bool, opaque)]
        #[qproperty(bool, bold_intense, cxx_name = "boldIntense")]
        #[qproperty(bool, auto_copy, cxx_name = "autoCopy")]
        #[qproperty(bool, alternate_scrolling, cxx_name = "alternateScrolling")]
        #[qproperty(QString, middle_click_paste, cxx_name = "middleClickPaste")]
        #[qproperty(i32, columns)]
        #[qproperty(i32, lines)]
        #[qproperty(bool, cursor_hidden, cxx_name = "cursorHidden")]
        #[qproperty(f64, cursor_fade, cxx_name = "cursorFade")]
        /// Pixels of the device per logical pixel, as 1.25 at a scale of 125 %: the grid
        /// starts on one of them, as its cells measure whole ones.
        #[qproperty(f64, pixel_ratio, cxx_name = "pixelRatio")]
        #[qproperty(bool, url_hints, cxx_name = "urlHints")]
        #[qproperty(QString, search_lines, cxx_name = "searchLines")]
        /// True when output came since the places of the matches were found last; QML finds
        /// them again a moment later, see `updateSearchLines`.
        #[qproperty(bool, search_lines_stale, cxx_name = "searchLinesStale")]
        /// Pixel rows of the rail of the scrollbar: `searchLines` has at most one match each.
        #[qproperty(i32, search_rows, cxx_name = "searchRows")]
        #[qproperty(f64, scroll_mark_y, cxx_name = "scrollMarkY")]
        #[qproperty(f64, scroll_mark_height, cxx_name = "scrollMarkHeight")]
        #[qproperty(i32, scroll_mark_serial, cxx_name = "scrollMarkSerial")]
        #[qproperty(bool, cursor_blinks, cxx_name = "cursorBlinks")]
        #[qproperty(bool, selection_mode, cxx_name = "selectionMode")]
        #[qproperty(f64, scroll_size, cxx_name = "scrollSize")]
        #[qproperty(f64, scroll_position, cxx_name = "scrollPosition")]
        #[qproperty(QString, preedit)]
        #[qproperty(f64, cursor_x, cxx_name = "cursorX")]
        #[qproperty(f64, cursor_y, cxx_name = "cursorY")]
        type TerminalItem = super::TerminalItemRust;

        #[qinvokable]
        #[cxx_override]
        unsafe fn paint(self: Pin<&mut Self>, painter: *mut QPainter);

        #[cxx_override]
        #[cxx_name = "paintLines"]
        unsafe fn paint_lines(self: Pin<&mut Self>, painter: *mut QPainter) -> i32;

        #[cxx_override]
        #[cxx_name = "paintCursor"]
        unsafe fn paint_cursor(
            self: Pin<&mut Self>,
            painter: *mut QPainter,
            alone: bool,
            may_keep: bool,
            kept: &mut bool,
        ) -> QRectF;

        #[cxx_override]
        #[cxx_name = "cursorRoom"]
        fn cursor_room(self: &Self) -> QSizeF;

        #[cxx_override]
        #[cxx_name = "cursorOpacity"]
        fn cursor_opacity(self: &Self) -> f64;

        /// Whether the frame is drawn on the graphics card where Qt Quick draws through its
        /// RHI, as the setting `Appearance/Renderer` says.
        #[cxx_override]
        #[cxx_name = "drawsOnGpu"]
        fn draws_on_gpu(self: &Self) -> bool;

        /// A frame for the graphics card was painted instead.
        #[cxx_override]
        #[cxx_name = "gpuFallback"]
        fn gpu_fallback(self: &Self);

        /// The text of the lines on the screen for screen readers; see `screen_text`.
        #[cxx_override]
        #[cxx_name = "accessibleText"]
        fn accessible_text(self: &Self) -> QString;

        /// The offset of the cursor in that text, or -1 where the view does not show it.
        #[cxx_override]
        #[cxx_name = "accessibleCursor"]
        fn accessible_cursor(self: &Self) -> i32;

        /// The offsets of the start and the end of the selection in that text, or -1 and -1.
        #[cxx_override]
        #[cxx_name = "accessibleSelection"]
        fn accessible_selection(self: &Self) -> QPoint;

        /// The cell of the character at an offset of that text, in item coordinates.
        #[cxx_override]
        #[cxx_name = "accessibleCharacterRect"]
        fn accessible_character_rect(self: &Self, offset: i32) -> QRectF;

        /// The offset in that text of the character at a point of the item, or -1.
        #[cxx_override]
        #[cxx_name = "accessibleOffsetAt"]
        fn accessible_offset_at(self: &Self, point: &QPointF) -> i32;

        /// The output since the last call for screen readers to say, or nothing; with
        /// `restart`, only notes where the cursor is. See `new_output`.
        #[cxx_override]
        #[cxx_name = "accessibleNewOutput"]
        fn accessible_new_output(self: &Self, restart: bool) -> QString;

        #[cxx_override]
        unsafe fn input_method_event(self: Pin<&mut Self>, event: *mut QInputMethodEvent);

        #[cxx_override]
        fn input_method_query(self: &Self, query: InputMethodQuery) -> QVariant;

        #[inherit]
        fn size(self: &Self) -> QSizeF;

        /// Paints the frame and the cursor again.
        #[inherit]
        #[cxx_name = "updateContent"]
        fn update(self: Pin<&mut Self>);

        /// Paints only the cursor again, or only shows more or less of it.
        #[inherit]
        #[cxx_name = "updateCursor"]
        fn update_cursor(self: Pin<&mut Self>);

        /// Paints the lines that changed again, or the whole frame where it cannot tell them.
        #[inherit]
        #[cxx_name = "updateLines"]
        fn update_lines(self: Pin<&mut Self>);

        /// Whether the item covers all its pixels, so that Qt draws it without blending.
        #[inherit]
        #[cxx_name = "setOpaquePainting"]
        fn set_opaque_painting(self: Pin<&mut Self>, opaque: bool);

        /// Applies a new pixel size to the grid.
        #[qinvokable]
        fn resize_to(self: Pin<&mut Self>, width: f64, height: f64);

        /// Re-reads scroll state after new output and repaints.
        #[qinvokable]
        fn refresh(self: Pin<&mut Self>);

        /// Handles a key: `QKeyEvent::key`, `modifiers`, `text` and `nativeScanCode`. Returns
        /// false if a blocked key should be indicated.
        #[qinvokable]
        fn key_press(self: Pin<&mut Self>, key: i32, modifiers: i32, text: &QString, scan_code: i32) -> bool;

        #[qinvokable]
        fn mouse_press(self: Pin<&mut Self>, x: f64, y: f64, button: i32, clicks: i32, modifiers: i32);

        #[qinvokable]
        fn mouse_move(self: Pin<&mut Self>, x: f64, y: f64, modifiers: i32);

        #[qinvokable]
        fn mouse_release(self: Pin<&mut Self>, x: f64, y: f64, button: i32, modifiers: i32);

        /// The wheel turned by `angle` (`angleDelta.y`) or, on a touchpad, `pixels`
        /// (`pixelDelta.y`) over `x`, `y`.
        #[qinvokable]
        fn wheel(self: Pin<&mut Self>, angle: i32, pixels: i32, x: f64, y: f64);

        /// The steps to zoom by after the wheel turned with Ctrl held; see `wheel`.
        #[qinvokable]
        fn wheel_zoom(self: Pin<&mut Self>, angle: i32, pixels: i32) -> i32;

        #[qinvokable]
        fn scroll_to_position(self: Pin<&mut Self>, position: f64);

        #[qinvokable]
        fn has_selection(self: &Self) -> bool;

        #[qinvokable]
        fn copy_selection(self: Pin<&mut Self>);

        #[qinvokable]
        fn paste(self: Pin<&mut Self>, selection: bool);

        #[qinvokable]
        fn select_all(self: Pin<&mut Self>);

        /// Selects the next match of a regular expression and scrolls to it.
        #[qinvokable]
        fn find(
            self: Pin<&mut Self>,
            pattern: &QString,
            backwards: bool,
            case_sensitive: bool,
            regular_expression: bool,
            highlight_all: bool,
        ) -> bool;

        /// While a pattern is typed: the nearest match above, within the screen and some
        /// lines more. 1 when it found one, 0 when the pattern finds nothing at all, and -1
        /// when it found none so near; then `find` decides, and the marks for the scrollbar
        /// come with it or with `updateSearchLines`.
        #[qinvokable]
        #[cxx_name = "findWhileTyping"]
        fn find_while_typing(
            self: Pin<&mut Self>,
            pattern: &QString,
            case_sensitive: bool,
            regular_expression: bool,
            highlight_all: bool,
        ) -> i32;

        #[qinvokable]
        fn end_search(self: Pin<&mut Self>);

        /// Finds the places of the matches in the scrollback again, for the scrollbar.
        #[qinvokable]
        #[cxx_name = "updateSearchLines"]
        fn update_search_lines(self: Pin<&mut Self>);

        /// Forgets the matches, as for an empty search field.
        #[qinvokable]
        fn clear_search(self: Pin<&mut Self>);

        /// Scrolls during a selection that left the terminal.
        #[qinvokable]
        fn scroll_by(self: Pin<&mut Self>, lines: i32);

        #[qinvokable]
        fn select_line(self: Pin<&mut Self>);

        /// Starts or ends selecting with the keyboard.
        #[qinvokable]
        fn toggle_selection_mode(self: Pin<&mut Self>);

        /// Pastes dropped text, or shell-quoted paths for a newline-separated list of files.
        #[qinvokable]
        fn drop_text(self: Pin<&mut Self>, text: &QString, are_files: bool);

        /// The paths of dropped `urls`, one on each line, for `drop_text`; see
        /// `dropped_path`.
        #[qinvokable]
        fn local_paths(self: &Self, urls: &QList_QUrl) -> QString;

        /// `x,y,width` of the link at a position, in item coordinates, or an empty string.
        #[qinvokable]
        fn link_geometry(self: &Self, x: f64, y: f64, files: bool) -> QString;

        /// The address of the link at a position where it differs from its text, or an empty
        /// string; see `view::Link::hint`.
        #[qinvokable]
        fn link_hint(self: &Self, x: f64, y: f64) -> QString;

        /// Whether the pointer at a position is over another cell than at the last call, or the
        /// text, the scroll, the size or Ctrl changed since: only then can the link and the
        /// color under it be others.
        #[qinvokable]
        #[cxx_name = "hoverChanged"]
        fn hover_changed(self: &Self, x: f64, y: f64, control: bool) -> bool;

        /// The pointer left: the next `hoverChanged` is true wherever it comes back.
        #[qinvokable]
        #[cxx_name = "forgetHover"]
        fn forget_hover(self: &Self);

        #[qinvokable]
        fn clear_selection(self: Pin<&mut Self>);

        #[qinvokable]
        fn clear_scrollback(self: Pin<&mut Self>);

        /// The link at a position, or an empty string.
        #[qinvokable]
        fn link_at(self: &Self, x: f64, y: f64) -> QString;

        /// A color named by the word at a position, as `#rrggbb`, or an empty string.
        #[qinvokable]
        fn color_at(self: &Self, x: f64, y: f64) -> QString;

        /// Whether the selection covers a position.
        #[qinvokable]
        fn selection_contains(self: &Self, x: f64, y: f64) -> bool;

        /// The selection as text, for dragging it away.
        #[qinvokable]
        fn selection_text(self: &Self) -> QString;
    }

    impl cxx_qt::Initialize for TerminalItem {}
    impl cxx_qt::Threading for TerminalItem {}
}

impl cxx_qt::Initialize for qobject::TerminalItem {
    fn initialize(mut self: Pin<&mut Self>) {
        // SAFETY: the pointer is only used during the call.
        unsafe { qobject::rk_enable_input_method(self.as_mut().get_unchecked_mut()) };
        // An opaque terminal paints its background over all of it: Qt then draws it without
        // blending and leaves out what lies behind.
        let opaque = *self.opaque();
        self.as_mut().set_opaque_painting(opaque);
        self.as_mut()
            .on_opaque_changed(|mut item| {
                let opaque = *item.opaque();
                item.as_mut().set_opaque_painting(opaque);
                item.update();
            })
            .release();
        self.as_mut()
            .on_focused_changed(|mut item| {
                item.as_mut().report_focus();
                // A cursor without the focus is a hollow block; nothing else of the frame changes.
                item.update_cursor();
            })
            .release();
        self.as_mut()
            .on_cursor_hidden_changed(qobject::TerminalItem::update_cursor)
            .release();
        self.as_mut()
            .on_cursor_fade_changed(qobject::TerminalItem::update_cursor)
            .release();
        self.as_mut()
            .on_pixel_ratio_changed(|mut item| {
                let fonts = item.cursor_fonts.wrapping_add(1);
                item.as_mut().rust_mut().cursor_fonts = fonts;
                item.update();
            })
            .release();
        self.as_mut()
            .on_term_font_changed(|mut item| {
                let fonts = item.cursor_fonts.wrapping_add(1);
                item.as_mut().rust_mut().cursor_fonts = fonts;
                item.update();
            })
            .release();
        self.on_url_hints_changed(qobject::TerminalItem::update).release();
    }
}

/// What the text for screen readers was made from: the count of changes of the text, the
/// scroll of the view and the size of the screen.
type ScreenTextKey = (u64, usize, usize, usize);

pub struct TerminalItemRust {
    /// The text of the screen for screen readers, with what it was made from; made when a
    /// screen reader asks, and kept until the text or the view changes.
    screen_text: std::cell::RefCell<Option<(ScreenTextKey, ScreenText, QString)>>,
    /// Where the cursor was when screen readers were told of output last.
    new_output: std::cell::RefCell<NewOutput>,
    /// Whether the user typed into the terminal since then, whose echo a screen reader says
    /// itself.
    typed: std::cell::Cell<bool>,
    /// What the pointer was over last: its cell, the scroll, the size, Ctrl and the count of
    /// changes of the text; see `hover_changed`.
    hover_key: std::cell::Cell<Option<HoverKey>>,
    terminal_id: i32,
    term_font: QFont,
    preedit: QString,
    cell_width: f64,
    cell_height: f64,
    ascent: f64,
    focused: bool,
    keyboard_enabled: bool,
    opaque: bool,
    bold_intense: bool,
    auto_copy: bool,
    alternate_scrolling: bool,
    middle_click_paste: QString,
    columns: i32,
    lines: i32,
    cursor_hidden: bool,
    cursor_fade: f64,
    pixel_ratio: f64,
    url_hints: bool,
    search_lines: QString,
    search_lines_stale: bool,
    search_rows: i32,
    scroll_mark_y: f64,
    scroll_mark_height: f64,
    scroll_mark_serial: i32,
    cursor_blinks: bool,
    selection_mode: bool,
    scroll_size: f64,
    scroll_position: f64,
    cursor_x: f64,
    cursor_y: f64,
    /// Selection, search and the mouse, in the core.
    view: View,
    /// Where the left button went down, to tell a click from a selection.
    press_position: Option<(f64, f64)>,
    /// The words on the screen that the link numbers were found in.
    hint_words: Vec<view::HintWord>,
    /// What the last refresh read from the terminal for the properties of the item.
    read: Option<Read>,
    /// How often the properties were refreshed, so that a refresh that a frame queued can see
    /// that one came since.
    refreshes: u64,
    /// A frame queued a refresh of the properties that has not run yet.
    properties_queued: bool,
    /// Whether the last frame showed only what the emulator tells changes of, so that the next
    /// may paint only the lines that changed; see `paint_lines`.
    plain_last: bool,
    /// The text of the badge that the image shows, if any: a frame of lines paints it again
    /// in its bands, and a new text needs a whole frame.
    badge_drawn: Option<String>,
    /// Counts the looks for files among them, so that an old one is dropped.
    hint_generation: u64,
    /// A thread looks for files; on a drive that hangs it may never come back.
    hint_looking: Arc<AtomicBool>,
    /// What the image of the cursor shows: its cells and paints, and the fonts it was drawn
    /// with, counted by `cursor_fonts`. The same again keeps the image.
    cursor_drawn: Option<(render::Rect, Vec<Paint>, u32)>,
    /// Counts the changes of the font and the scale, which change the look of the same paints.
    cursor_fonts: u32,
}

/// See [`TerminalItemRust::hover_key`].
#[derive(Clone, Copy, PartialEq, Eq)]
struct HoverKey {
    line: i32,
    column: usize,
    scrolled: usize,
    columns: usize,
    lines: usize,
    control: bool,
    changes: u64,
}

impl Default for TerminalItemRust {
    fn default() -> Self {
        Self {
            screen_text: std::cell::RefCell::new(None),
            new_output: std::cell::RefCell::default(),
            typed: std::cell::Cell::new(false),
            hover_key: std::cell::Cell::new(None),
            terminal_id: -1,
            term_font: QFont::default(),
            preedit: QString::default(),
            cell_width: 1.0,
            cell_height: 1.0,
            ascent: 0.0,
            focused: false,
            keyboard_enabled: true,
            opaque: true,
            bold_intense: true,
            auto_copy: true,
            alternate_scrolling: true,
            middle_click_paste: QString::from("selection"),
            columns: 0,
            lines: 0,
            cursor_hidden: false,
            cursor_fade: 1.0,
            pixel_ratio: 1.0,
            url_hints: false,
            search_lines: QString::default(),
            search_lines_stale: false,
            search_rows: 1000,
            scroll_mark_y: 0.0,
            scroll_mark_height: 0.0,
            scroll_mark_serial: 0,
            cursor_blinks: false,
            selection_mode: false,
            scroll_size: 1.0,
            scroll_position: 0.0,
            cursor_x: 0.0,
            cursor_y: 0.0,
            view: View::default(),
            press_position: None,
            hint_words: Vec::new(),
            read: None,
            refreshes: 0,
            properties_queued: false,
            plain_last: false,
            badge_drawn: None,
            hint_generation: 0,
            hint_looking: Arc::default(),
            cursor_drawn: None,
            cursor_fonts: 0,
        }
    }
}

/// How long the files among the words of the link numbers may take to look up.
const HINT_FILES_TIME: Duration = Duration::from_millis(100);

/// Types text from the clipboard or a drop into a terminal as its shell expects pasted text:
/// in brackets where it understands them, else after asking if the text would run commands.
pub fn paste_into(terminal: TerminalId, text: String) {
    let Some(backend) = terminal::backend(terminal) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let bracketed = backend.lock().mode().contains(TermMode::BRACKETED_PASTE);
    // Without bracketed paste the shell runs every line as soon as it arrives. The question
    // goes through the queue, since this can run inside a call of the controller.
    if !bracketed && would_execute(&text) {
        crate::controller::queue(move |controller| controller.ask_paste(terminal, text));
        return;
    }
    backend.write_user_input(prepare_paste(&text, bracketed).into_bytes());
}

/// The path of a dropped file as the shell takes it, from its local path as Qt gives it
/// (`QUrl::toLocalFile`), or the address of anything else as it is. Windows gets its own
/// separators, `C:\Users\…`. A name with a line break or another control character is left
/// out: it would fall into two paths, and no shell takes it safely.
fn dropped_path(local: Option<String>, address: String, windows: bool) -> Option<String> {
    let path = match local {
        Some(path) if windows => path.replace('/', "\\"),
        Some(path) => path,
        None => address,
    };
    (!path.is_empty() && !path.chars().any(char::is_control)).then_some(path)
}

/// The paths of dropped `urls`, one on each line; see [`dropped_path`].
fn local_paths_of(urls: &cxx_qt_lib::QList<cxx_qt_lib::QUrl>, windows: bool) -> String {
    let paths: Vec<String> = urls
        .iter()
        .filter_map(|url| {
            let local = url.to_local_file().map(|path| path.to_string());
            dropped_path(local, url.to_qstring().to_string(), windows)
        })
        .collect();
    paths.join("\n")
}

/// What a drop on a terminal types: dropped text as pasted text, whose lines must not run
/// unasked, or the dropped files, a path on each line, quoted for the shell of the terminal;
/// a path it cannot take safely is left out.
pub fn drop_into(terminal: TerminalId, text: String, are_files: bool) {
    if !are_files {
        paste_into(terminal, text);
        return;
    }
    let Some(backend) = terminal::backend(terminal) else {
        return;
    };
    let quoted = text
        .lines()
        .filter_map(|path| backend.quote_path(path))
        .collect::<Vec<_>>()
        .join(" ");
    if !quoted.is_empty() {
        backend.write_user_input(quoted.into_bytes());
    }
}

/// The size of a terminal item and of its cells.
#[derive(Clone, Copy)]
struct Cells {
    width: f64,
    height: f64,
    cell_width: f64,
    cell_height: f64,
}

impl Cells {
    /// The cell at item coordinates, and the side within it. It has to come from the same
    /// lock of `term` as what reads the cell: in between, the program can switch to the
    /// alternate screen or clear the scrollback, and the point would be off the grid.
    fn at<T>(self, term: &Term<T>, x: f64, y: f64) -> (Point, Side) {
        let (columns, lines) = (term.columns(), term.screen_lines());
        let (origin_x, origin_y) = terminal::text_origin(
            self.width,
            self.height,
            columns as f64 * self.cell_width,
            lines as f64 * self.cell_height,
        );
        let (x, y) = (x - origin_x, y - origin_y);
        let column = ((x / self.cell_width).floor().max(0.0) as usize).min(columns - 1);
        let line = ((y / self.cell_height).floor().max(0.0) as i32).min(lines as i32 - 1);
        let side = if x / self.cell_width - (column as f64) < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let offset = term.grid().display_offset() as i32;
        (Point::new(Line(line - offset), Column(column)), side)
    }
}

impl qobject::TerminalItem {
    fn backend(&self) -> Option<std::sync::Arc<terminal::Backend>> {
        terminal::backend(*self.terminal_id())
    }

    /// Reads the terminal and the text of its screen for screen readers, which it makes anew
    /// only after the text, the scroll or the size changed.
    fn with_screen_text<R>(&self, read: impl FnOnce(&Term<terminal::Proxy>, &ScreenText, &QString) -> R) -> Option<R> {
        let backend = self.backend()?;
        let term = backend.lock();
        let key = (
            backend.changes(),
            term.grid().display_offset(),
            term.columns(),
            term.screen_lines(),
        );
        let mut cache = self.screen_text.borrow_mut();
        if cache.as_ref().is_none_or(|(made, ..)| *made != key) {
            let screen = ScreenText::new(&term);
            let text = QString::from(screen.text());
            *cache = Some((key, screen, text));
        }
        let (_, screen, text) = cache.as_ref()?;
        Some(read(&term, screen, text))
    }

    fn accessible_text(&self) -> QString {
        self.with_screen_text(|_, _, text| text.clone()).unwrap_or_default()
    }

    fn accessible_cursor(&self) -> i32 {
        self.with_screen_text(|term, screen, _| screen.cursor(term))
            .flatten()
            .map_or(-1, |offset| offset as i32)
    }

    fn accessible_selection(&self) -> QPoint {
        self.with_screen_text(|term, screen, _| screen.selection(term))
            .flatten()
            .map_or_else(
                || QPoint::new(-1, -1),
                |(start, end)| QPoint::new(start as i32, end as i32),
            )
    }

    fn accessible_character_rect(&self, offset: i32) -> QRectF {
        let Ok(offset) = usize::try_from(offset) else {
            return QRectF::default();
        };
        self.with_screen_text(|term, screen, _| {
            let (line, column) = screen.cell(offset);
            let (origin_x, origin_y) = self.text_origin(term.columns(), term.screen_lines());
            let (width, height) = (*self.cell_width(), *self.cell_height());
            QRectF::new(
                origin_x + column as f64 * width,
                origin_y + line as f64 * height,
                width,
                height,
            )
        })
        .unwrap_or_default()
    }

    fn accessible_new_output(&self, restart: bool) -> QString {
        let Some(backend) = self.backend() else {
            return QString::default();
        };
        let term = backend.lock();
        let typed = self.typed.replace(false);
        let mut output = self.new_output.borrow_mut();
        if restart {
            *output = NewOutput::default();
        }
        output
            .take(&term, typed)
            .map_or_else(QString::default, |text| QString::from(text.as_str()))
    }

    fn accessible_offset_at(&self, point: &QPointF) -> i32 {
        self.with_screen_text(|term, screen, _| {
            let (origin_x, origin_y) = self.text_origin(term.columns(), term.screen_lines());
            let column = ((point.x() - origin_x) / *self.cell_width()).floor();
            let line = ((point.y() - origin_y) / *self.cell_height()).floor();
            let inside =
                (0.0..term.columns() as f64).contains(&column) && (0.0..term.screen_lines() as f64).contains(&line);
            inside.then(|| screen.offset(line as usize, column as usize) as i32)
        })
        .flatten()
        .unwrap_or(-1)
    }

    /// The size of the item and of its cells, to find cells under a terminal locked later.
    fn cells(&self) -> Cells {
        let size = self.size();
        Cells {
            width: size.width(),
            height: size.height(),
            cell_width: *self.cell_width(),
            cell_height: *self.cell_height(),
        }
    }

    /// Top left corner of the grid in item coordinates, on a pixel of the device: with cells of
    /// whole pixels, every cell then starts on one, and lines are as wide in each.
    fn text_origin(&self, columns: usize, lines: usize) -> (f64, f64) {
        let size = self.size();
        let (x, y) = terminal::text_origin(
            size.width(),
            size.height(),
            columns as f64 * *self.cell_width(),
            lines as f64 * *self.cell_height(),
        );
        let ratio = self.pixel_ratio().max(0.25);
        ((x * ratio).round() / ratio, (y * ratio).round() / ratio)
    }

    fn grid_for(&self, width: f64, height: f64) -> (u16, u16) {
        // The item excludes the scrollbar, which `grid_size` expects to be included.
        terminal::grid_size(
            (width + terminal::scrollbar_space()) as i32,
            height as i32,
            *self.cell_width(),
            *self.cell_height(),
        )
    }

    fn resize_to(mut self: Pin<&mut Self>, width: f64, height: f64) {
        let (columns, lines) = self.as_ref().grid_for(width, height);
        self.as_mut().set_columns(columns.into());
        self.as_mut().set_lines(lines.into());
        if let Some(backend) = self.as_ref().backend() {
            backend.resize(columns, lines, *self.cell_width() as u16, *self.cell_height() as u16);
        }
        self.refresh();
    }

    fn refresh(self: Pin<&mut Self>) {
        crate::reentry::reentry!("TerminalItem::refresh");
        self.refresh_now();
    }

    /// [`Self::refresh`] where another guarded method calls it itself.
    fn refresh_now(mut self: Pin<&mut Self>) {
        stats::count(stats::Count::Refreshes);
        terminal::frame_asked(*self.terminal_id());
        self.as_mut().refresh_properties();
        stats::key(*self.terminal_id(), stats::Step::Refreshed);
        #[cfg(feature = "test-hooks")]
        slow_refresh();
        // Output changes lines of the screen, which the emulator tells; everything else that
        // changes what a frame shows asks for a whole one, or makes the next one whole.
        self.update_lines();
    }

    /// Sets what the item tells QML of the terminal: the scrollbar, the place of the cursor for
    /// input methods, whether the cursor blinks, and the selection mode.
    fn refresh_properties(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().refreshes += 1;
        if let Some(backend) = self.as_ref().backend() {
            let term = backend.lock();
            let read = Read::of(&term);
            let (origin_x, origin_y) = self.as_ref().text_origin(term.columns(), term.screen_lines());
            drop(term);
            self.as_mut().rust_mut().read = Some(read);
            let Read {
                history,
                lines,
                offset,
                cursor,
                blinks,
                selection_mode,
            } = read;
            let (history, lines, offset) = (history as f64, lines as f64, offset as f64);
            self.as_mut().set_cursor_blinks(blinks);
            self.as_mut().set_selection_mode(selection_mode);
            let total = history + lines;
            self.as_mut().set_scroll_size(lines / total);
            self.as_mut().set_scroll_position((history - offset) / total);
            let x = origin_x + cursor.column.0 as f64 * *self.cell_width();
            // A cursor below the screen, while the view is scrolled back, keeps the input method
            // at its last line.
            let line = (f64::from(cursor.line.0) + offset).clamp(0.0, (lines - 1.0).max(0.0));
            let y = origin_y + line * *self.cell_height();
            // QML follows each move with the input method, which asks the item where it is.
            if self.cursor_x().to_bits() != x.to_bits() || self.cursor_y().to_bits() != y.to_bits() {
                stats::count(stats::Count::CursorMoves);
            }
            self.as_mut().set_cursor_x(x);
            self.as_mut().set_cursor_y(y);
            // The places of the matches move as the scrollback grows. Finding them runs over
            // the whole scrollback, so not for every frame.
            if !self.search_lines().is_empty() {
                self.as_mut().set_search_lines_stale(true);
            }
        }
    }

    /// Output that came after the last refresh read the terminal shows in the frame that paints
    /// now, but nothing would refresh the properties for it: the report of output waits for
    /// this frame and holds back further ones meanwhile. Where the terminal differs from what
    /// the properties were read from, they are refreshed on the thread of Qt, unless a refresh
    /// comes first, as under more output. Called while the frame holds the terminal.
    fn follow_output<T: EventListener>(mut self: Pin<&mut Self>, term: &Term<T>) {
        if self.properties_queued || self.read == Some(Read::of(term)) {
            return;
        }
        self.as_mut().rust_mut().properties_queued = true;
        let seen = self.refreshes;
        let _ = self.qt_thread().queue(move |mut item| {
            item.as_mut().rust_mut().properties_queued = false;
            if item.refreshes == seen {
                item.refresh_properties();
            }
        });
    }

    /// Runs `action` on the view with the locked terminal, then carries out its effects.
    fn handle(
        mut self: Pin<&mut Self>,
        action: impl FnOnce(&mut View, &mut Term<terminal::Proxy>, &Context) -> Vec<Effect>,
    ) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let options = terminal::options().unwrap_or_default();
        let directory = || backend.working_directory();
        // With its keyboard blocked, the program sees the mouse no more than the keys.
        let context = Context {
            options: &options,
            tracks_mouse: backend.tracks_mouse() && *self.keyboard_enabled(),
            directory: &directory,
        };
        crate::reentry::reentry!("TerminalItem::handle");
        let effects = {
            let mut term = backend.lock();
            action(&mut self.as_mut().rust_mut().view, &mut term, &context)
        };
        self.apply(effects);
    }

    fn apply(mut self: Pin<&mut Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Type(bytes) => {
                    self.rust().typed.set(true);
                    if let Some(backend) = self.as_ref().backend() {
                        backend.write_user_input(bytes);
                    }
                }
                Effect::Write(bytes) => {
                    if let Some(backend) = self.as_ref().backend() {
                        backend.write(bytes);
                    }
                }
                Effect::OpenLink(link) => terminal::open_link(&link),
                Effect::OpenLook(look) => {
                    if let Some(link) = self.as_ref().look(look) {
                        terminal::open_link(&link.target);
                    }
                }
                Effect::Copy(text) => frontend().copy(&text, Selection::Clipboard),
                Effect::CopyPrimary(text) => frontend().copy(&text, Selection::Primary),
                Effect::Paste { selection } => self.as_mut().paste(selection),
                Effect::Scroll(lines) => self.as_mut().scroll_lines(lines),
                Effect::SelectionMode(active) => self.as_mut().set_selection_mode(active),
                Effect::Hints(shown) => self.as_mut().set_url_hints(shown),
                Effect::Refresh => self.as_mut().refresh_now(),
                Effect::Repaint => self.as_mut().update(),
            }
        }
    }

    fn key_press(self: Pin<&mut Self>, key: i32, modifiers: i32, text: &QString, scan_code: i32) -> bool {
        let (qt_key, qt_modifiers) = (key, modifiers);
        let (key, modifiers) = (qt_input::key(key), qt_input::modifiers(modifiers));
        if !*self.keyboard_enabled() {
            return modifiers.intersects(Modifiers::SHIFT | Modifiers::ALT | Modifiers::CONTROL);
        }
        let base = match qt_input::key(kde::rk_base_key(qt_key, qt_modifiers, scan_code, text)) {
            crate::input::Key::Character(base) => Some(base),
            _ => None,
        };
        stats::key(*self.terminal_id(), stats::Step::Pressed);
        let text = text.to_string();
        let physical = view::Physical {
            digit: qt_input::digit_key(scan_code),
            base,
        };
        self.handle(|view, term, context| view.key_at(term, key, physical, modifiers, &text, context));
        true
    }

    /// # Safety
    ///
    /// `event` must be valid for the duration of the call, which Qt guarantees.
    pub unsafe fn input_method_event(mut self: Pin<&mut Self>, event: *mut qobject::QInputMethodEvent) {
        // SAFETY: Qt keeps the event valid during this call.
        let (commit, preedit) = unsafe {
            (
                qobject::rk_input_commit_string(event),
                qobject::rk_input_preedit_string(event),
            )
        };
        if !commit.is_empty() {
            self.as_mut().commit_text(&commit);
        }
        self.set_preedit(preedit);
    }

    fn input_method_query(&self, query: qobject::InputMethodQuery) -> QVariant {
        crate::reentry::reentry!("TerminalItem::input_method_query");
        stats::count(stats::Count::InputMethodQueries);
        match query {
            qobject::InputMethodQuery::ImEnabled => QVariant::from(&true),
            qobject::InputMethodQuery::ImCursorRectangle => QVariant::from(&QRectF::new(
                *self.cursor_x(),
                *self.cursor_y(),
                *self.cell_width(),
                *self.cell_height(),
            )),
            _ => QVariant::default(),
        }
    }

    /// Tells programs such as Vim and tmux about focus changes, if they asked for it.
    fn report_focus(self: Pin<&mut Self>) {
        let focused = *self.focused();
        if let Some(backend) = self.as_ref().backend() {
            let mut term = backend.lock();
            term.is_focused = focused;
            let wanted = term.mode().contains(TermMode::FOCUS_IN_OUT);
            drop(term);
            if wanted {
                backend.write(if focused {
                    b"\x1b[I".to_vec()
                } else {
                    b"\x1b[O".to_vec()
                });
            }
        }
    }

    fn toggle_selection_mode(self: Pin<&mut Self>) {
        self.handle(|_, term, _| view::toggle_selection_mode(term));
    }

    fn scroll_by(mut self: Pin<&mut Self>, lines: i32) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let moved = view::scroll(&mut backend.lock(), lines);
        // At the end of the history, a selection dragged past the edge scrolls nowhere.
        if moved != 0 {
            self.as_mut().refresh();
        }
    }

    #[allow(clippy::unused_self, reason = "QML calls it on the item")]
    fn local_paths(&self, urls: &cxx_qt_lib::QList<cxx_qt_lib::QUrl>) -> QString {
        QString::from(&local_paths_of(urls, cfg!(windows)))
    }

    fn drop_text(self: Pin<&mut Self>, text: &QString, are_files: bool) {
        if !*self.keyboard_enabled() {
            return;
        }
        drop_into(*self.terminal_id(), text.to_string(), are_files);
    }

    fn commit_text(mut self: Pin<&mut Self>, text: &QString) {
        if !*self.keyboard_enabled() {
            return;
        }
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let changes = {
            let mut term = backend.lock();
            let changes = view::typing_changes_view(&term);
            term.selection = None;
            changes
        };
        self.rust().typed.set(true);
        backend.write_user_input(text.to_string().into_bytes());
        // As with a key: the echo brings its own frame.
        if changes {
            self.as_mut().refresh();
        }
    }

    fn mouse_press(mut self: Pin<&mut Self>, x: f64, y: f64, button: i32, clicks: i32, modifiers: i32) {
        let (button, modifiers) = (qt_input::button(button), qt_input::modifiers(modifiers));
        let cells = self.as_ref().cells();
        let middle_paste = match self.middle_click_paste().to_string().as_str() {
            "none" => None,
            source => Some(source == "selection"),
        };
        self.as_mut().handle(|view, term, context| {
            let cell = cells.at(term, x, y);
            view.press(term, cell, button, clicks, modifiers, middle_paste, context)
        });
        if self.view.selecting() {
            self.as_mut().rust_mut().press_position = Some((x, y));
        }
    }

    fn mouse_move(self: Pin<&mut Self>, x: f64, y: f64, modifiers: i32) {
        let modifiers = qt_input::modifiers(modifiers);
        let cells = self.as_ref().cells();
        self.handle(|view, term, context| {
            let cell = cells.at(term, x, y);
            view.motion(term, cell, modifiers, context)
        });
    }

    fn mouse_release(mut self: Pin<&mut Self>, x: f64, y: f64, button: i32, modifiers: i32) {
        let (button, modifiers) = (qt_input::button(button), qt_input::modifiers(modifiers));
        let cells = self.as_ref().cells();
        let press = self.as_mut().rust_mut().press_position.take();
        let clicked = press.is_some_and(|(press_x, press_y)| (press_x - x).abs() < 3.0 && (press_y - y).abs() < 3.0);
        let auto_copy = *self.auto_copy();
        self.handle(|view, term, context| {
            let point = Some(cells.at(term, x, y).0);
            view.release(term, point, button, modifiers, clicked, auto_copy, context)
        });
    }

    fn wheel(self: Pin<&mut Self>, angle: i32, pixels: i32, x: f64, y: f64) {
        let cells = self.as_ref().cells();
        // The arrow keys that the wheel sends are input from the keyboard.
        let alternate_scrolling = *self.alternate_scrolling() && *self.keyboard_enabled();
        let turn = view::wheel_turn(angle, pixels, *self.cell_height());
        self.handle(|view, term, context| {
            let point = Some(cells.at(term, x, y).0);
            view.wheel(term, point, turn, alternate_scrolling, context)
        });
    }

    fn wheel_zoom(mut self: Pin<&mut Self>, angle: i32, pixels: i32) -> i32 {
        let turn = view::wheel_turn(angle, pixels, *self.cell_height());
        self.as_mut().rust_mut().view.wheel_zoom(turn)
    }

    /// Scrolls the view and marks the lines that came in for a moment.
    fn scroll_lines(mut self: Pin<&mut Self>, lines: i32) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let mut term = backend.lock();
        let moved = view::scroll(&mut term, lines);
        let screen_lines = term.screen_lines() as i32;
        let (_, origin_y) = self.as_ref().text_origin(term.columns(), term.screen_lines());
        drop(term);
        // The wheel at the end of the history, or the scrollbar within a line, moves nothing.
        if moved == 0 {
            return;
        }
        let count = moved.abs().min(screen_lines);
        let first = if moved > 0 { 0 } else { screen_lines - count };
        let cell_height = *self.cell_height();
        self.as_mut()
            .set_scroll_mark_y(origin_y + f64::from(first) * cell_height);
        self.as_mut().set_scroll_mark_height(f64::from(count) * cell_height);
        let serial = self.scroll_mark_serial().wrapping_add(1);
        self.as_mut().set_scroll_mark_serial(serial);
        self.as_mut().refresh_now();
    }

    fn scroll_to_position(mut self: Pin<&mut Self>, position: f64) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let term = backend.lock();
        let history = term.grid().history_size() as f64;
        let total = history + term.screen_lines() as f64;
        let offset = (history - position * total).round() as i32;
        let current = term.grid().display_offset() as i32;
        drop(term);
        self.as_mut().scroll_lines(offset - current);
    }

    fn has_selection(&self) -> bool {
        self.backend()
            .is_some_and(|backend| backend.lock().selection.as_ref().is_some_and(|s| !s.is_empty()))
    }

    fn copy_selection(mut self: Pin<&mut Self>) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let options = terminal::options().unwrap_or_default();
        let term = backend.lock();
        let Some(text) = view::selected_text(&term, &options) else {
            return;
        };
        let html = if options.copy_html {
            view::selection_html(&term, *self.bold_intense())
        } else {
            String::new()
        };
        // The clipboard takes copies of both, which the terminal need not wait for.
        drop(term);
        frontend().copy_rich(&text, &html);
        if options.clear_on_copy {
            backend.lock().selection = None;
            self.as_mut().update();
        }
    }

    fn paste(self: Pin<&mut Self>, selection: bool) {
        if !*self.keyboard_enabled() {
            return;
        }
        let source = if selection {
            Selection::Primary
        } else {
            Selection::Clipboard
        };
        paste_into(*self.terminal_id(), frontend().paste(source));
    }

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "called from QML, which has no enums for this"
    )]
    fn find(
        mut self: Pin<&mut Self>,
        pattern: &QString,
        backwards: bool,
        case_sensitive: bool,
        regular_expression: bool,
        highlight_all: bool,
    ) -> bool {
        let Some(backend) = self.as_ref().backend() else {
            return false;
        };
        let found = {
            let mut term = backend.lock();
            let pattern = pattern.to_string();
            let view = &mut self.as_mut().rust_mut().view;
            view.find(
                &mut term,
                &pattern,
                backwards,
                case_sensitive,
                regular_expression,
                highlight_all,
            )
        };
        self.as_mut().refresh();
        self.as_mut().update_search_lines();
        found
    }

    fn find_while_typing(
        mut self: Pin<&mut Self>,
        pattern: &QString,
        case_sensitive: bool,
        regular_expression: bool,
        highlight_all: bool,
    ) -> i32 {
        /// Lines above the screen that a search while typing reads: the whole history would
        /// take each key long in a long one.
        const NEAR: usize = 1000;
        let Some(backend) = self.as_ref().backend() else {
            return 0;
        };
        let found = {
            let mut term = backend.lock();
            let lines = term.screen_lines() + NEAR;
            let pattern = pattern.to_string();
            let view = &mut self.as_mut().rust_mut().view;
            view.find_near(
                &mut term,
                &pattern,
                case_sensitive,
                regular_expression,
                highlight_all,
                lines,
            )
        };
        self.as_mut().refresh();
        match found {
            Some(true) => 1,
            Some(false) => 0,
            None => -1,
        }
    }

    /// Publishes where the matches lie in the scrollback, for the scrollbar.
    fn update_search_lines(mut self: Pin<&mut Self>) {
        let Some(backend) = self.as_ref().backend() else {
            return;
        };
        let lines = {
            let term = backend.lock();
            let rows = usize::try_from(*self.search_rows()).unwrap_or(1);
            self.as_mut().rust_mut().view.search_lines(&term, rows)
        };
        let json = lines.map(|lines| serde_json::to_string(&lines).unwrap_or_default());
        self.as_mut().set_search_lines(kde::qs(&json.unwrap_or_default()));
        self.as_mut().set_search_lines_stale(false);
    }

    fn clear_search(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().view.clear_search();
        self.as_mut().update_search_lines();
        self.update();
    }

    fn end_search(mut self: Pin<&mut Self>) {
        if let Some(backend) = self.as_ref().backend() {
            let mut term = backend.lock();
            self.as_mut().rust_mut().view.end_search(&mut term);
        }
        self.as_mut().set_search_lines(QString::default());
        self.as_mut().set_search_lines_stale(false);
        self.as_mut().update();
    }

    fn clear_selection(mut self: Pin<&mut Self>) {
        if let Some(backend) = self.as_ref().backend() {
            backend.lock().selection = None;
        }
        self.as_mut().update();
    }

    fn clear_scrollback(mut self: Pin<&mut Self>) {
        if let Some(backend) = self.as_ref().backend() {
            backend.lock().clear_screen(ClearMode::Saved);
            kudari_core::memory::release_later();
        }
        self.as_mut().refresh();
    }

    /// The link under a point of the item.
    /// The link at `x`, `y`. Only finding it locks the terminal; the look for a file comes
    /// after, see [`Self::look`].
    fn link(&self, x: f64, y: f64, files: bool) -> Option<view::Link> {
        stats::count(stats::Count::LinkLookups);
        let backend = self.backend()?;
        let options = terminal::options().unwrap_or_default();
        let found = {
            let term = backend.lock();
            let (point, _) = self.cells().at(&term, x, y);
            view::find_link(&term, point, files, &options)
        };
        match found? {
            view::Found::Link(link) => Some(link),
            view::Found::Look(look) => self.look(look),
        }
    }

    /// Looks for the file of a link on the thread for looks at the file system, for at most
    /// [`file_looks::TIME`]: a slow or hanging drive leaves the link out instead of holding up
    /// the window. The working directory is asked there as well, as it takes system calls.
    fn look(&self, look: view::Look) -> Option<view::Link> {
        let backend = self.backend()?;
        let schemes = terminal::options().unwrap_or_default().link_schemes;
        file_looks::within(file_looks::TIME, move || {
            look.resolve(&|| backend.working_directory(), &schemes)
        })
        .flatten()
    }

    fn color_at(&self, x: f64, y: f64) -> QString {
        let Some(backend) = self.backend() else {
            return QString::default();
        };
        let term = backend.lock();
        let (point, _) = self.cells().at(&term, x, y);
        let word = view::color_word_at(&term, point);
        drop(term);
        word.map_or_else(QString::default, |word| kde::rk_color_from_text(&kde::qs(&word)))
    }

    fn selection_contains(&self, x: f64, y: f64) -> bool {
        self.backend().is_some_and(|backend| {
            let term = backend.lock();
            view::selection_contains(&term, self.cells().at(&term, x, y).0)
        })
    }

    fn selection_text(&self) -> QString {
        let options = terminal::options().unwrap_or_default();
        self.backend()
            .and_then(|backend| view::selected_text(&backend.lock(), &options))
            .map_or_else(QString::default, |text| kde::qs(&text))
    }

    fn link_at(&self, x: f64, y: f64) -> QString {
        self.link(x, y, true)
            .map_or_else(QString::default, |link| kde::qs(&link.target))
    }

    fn link_geometry(&self, x: f64, y: f64, files: bool) -> QString {
        let Some((link, backend)) = self.link(x, y, files).zip(self.backend()) else {
            return QString::default();
        };
        let term = backend.lock();
        let offset = term.grid().display_offset() as i32;
        let (origin_x, origin_y) = self.text_origin(term.columns(), term.screen_lines());
        drop(term);
        let (cell_width, cell_height) = (*self.cell_width(), *self.cell_height());
        kde::qs(&format!(
            "{},{},{}",
            origin_x + link.start.column.0 as f64 * cell_width,
            origin_y + f64::from(link.start.line.0 + offset + 1) * cell_height - 1.0,
            link.cells as f64 * cell_width,
        ))
    }

    fn hover_changed(&self, x: f64, y: f64, control: bool) -> bool {
        let Some(backend) = self.backend() else {
            return true;
        };
        let key = {
            let term = backend.lock();
            let (point, _) = self.cells().at(&term, x, y);
            HoverKey {
                line: point.line.0,
                column: point.column.0,
                scrolled: term.grid().display_offset(),
                columns: term.columns(),
                lines: term.screen_lines(),
                control,
                changes: backend.changes(),
            }
        };
        self.rust().hover_key.replace(Some(key)) != Some(key)
    }

    fn forget_hover(&self) {
        self.rust().hover_key.set(None);
    }

    fn link_hint(&self, x: f64, y: f64) -> QString {
        self.link(x, y, false)
            .and_then(|link| link.hint)
            .map_or_else(QString::default, |hint| kde::qs(&hint))
    }

    fn select_line(mut self: Pin<&mut Self>) {
        if let Some(backend) = self.as_ref().backend() {
            view::select_line(&mut backend.lock());
        }
        self.as_mut().update();
    }

    fn select_all(mut self: Pin<&mut Self>) {
        if let Some(backend) = self.as_ref().backend() {
            view::select_all(&mut backend.lock());
        }
        self.as_mut().update();
    }

    /// Paints a frame; a panic meanwhile breaks only this terminal, which closes, rather than
    /// all of Kudari. The same holds for [`Self::paint_lines`] and [`Self::paint_cursor`].
    ///
    /// # Safety
    ///
    /// `painter` must be null or valid for the duration of the call, which Qt guarantees.
    pub unsafe fn paint(self: Pin<&mut Self>, painter: *mut qobject::QPainter) {
        let id = *self.terminal_id();
        // SAFETY: as the caller promises, passed on.
        let painted = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe { self.paint_now(painter) }));
        if painted.is_err() {
            terminal::fail(id);
        }
    }

    /// # Safety
    ///
    /// As for [`Self::paint`].
    unsafe fn paint_now(self: Pin<&mut Self>, painter: *mut qobject::QPainter) {
        #[cfg(feature = "test-hooks")]
        panic_when_asked();
        // SAFETY: Qt passes null or a painter that is valid during this call and stays in place.
        let Some(painter) = (unsafe { painter.as_mut() }) else {
            return;
        };
        // SAFETY: Qt keeps the painter in place during this call.
        let target = unsafe { Pin::new_unchecked(painter) };
        stats::paint(*self.terminal_id());
        terminal::frame_painted(*self.terminal_id());
        // The painter draws into the image of the item itself, which goes to the screen as it
        // is; see `RkImageItem` in qtbridge.h.
        self.paint_frame(target);
    }

    /// Paints the lines that changed since the last frame into the image that holds it: those
    /// that the emulator tells with a line on each side, for glyphs and lines that reach over.
    /// The whole frame where it tells all of them, or where this or the last frame shows what
    /// it does not tell changes of: a selection, the matches of a search, hints, a new badge, the
    /// history scrolled back. Gives what it did, as `RkImageItem::paintLines` reads it: the
    /// texture of the frame takes only the bands of the lines, or all of it after a whole frame.
    ///
    /// # Safety
    ///
    /// `painter` is null or a painter that stays valid and in place during the call.
    pub unsafe fn paint_lines(self: Pin<&mut Self>, painter: *mut qobject::QPainter) -> i32 {
        let id = *self.terminal_id();
        // SAFETY: as the caller promises, passed on.
        let painted = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe { self.paint_lines_now(painter) }));
        painted.unwrap_or_else(|_| {
            terminal::fail(id);
            0
        })
    }

    /// # Safety
    ///
    /// As for [`Self::paint_lines`].
    unsafe fn paint_lines_now(mut self: Pin<&mut Self>, painter: *mut qobject::QPainter) -> i32 {
        const NOTHING: i32 = 0;
        const PAINTED: i32 = 1;
        const WHOLE: i32 = 2;
        const ALL: i32 = 3;
        #[cfg(feature = "test-hooks")]
        panic_when_asked();
        // SAFETY: Qt passes null or a painter that is valid during this call and stays in place.
        let Some(painter) = (unsafe { painter.as_mut() }) else {
            return WHOLE;
        };
        // SAFETY: Qt keeps the painter in place during this call.
        let mut painter = unsafe { Pin::new_unchecked(painter) };
        let Some(backend) = self.as_ref().backend() else {
            return NOTHING;
        };
        terminal::frame_painted(*self.terminal_id());
        let options = terminal::options().unwrap_or_default();
        // Read before locking the terminal, as for a whole frame: this looks at the processes.
        let badge = options
            .badge
            .as_ref()
            .map(|badge| (backend.badge(&badge.format), badge));
        let scheme = colors::active();
        let mut clock = stats::Stopwatch::start();
        let bands = {
            let mut term = backend.lock();
            let changed = match term.damage() {
                TermDamage::Full => None,
                TermDamage::Partial(lines) => Some(lines.map(|line| line.line as i32).collect::<Vec<_>>()),
            };
            term.reset_damage();
            self.as_mut().follow_output(&term);
            let plain = self
                .as_ref()
                .plain(&term, badge.as_ref().map(|(text, _)| text.as_str()));
            let was_plain = std::mem::replace(&mut self.as_mut().rust_mut().plain_last, plain);
            // Decided before anything else is made. Under endless output the emulator tells all
            // lines in every frame: the whole frame is painted here, under the same lock, as
            // locking again would wait for the thread of the PTY once more.
            let Some(changed) = changed.filter(|_| plain && was_plain) else {
                stats::paint(*self.terminal_id());
                if !*self.opaque() {
                    let size = self.size();
                    kde::rk_painter_band(
                        painter.as_mut(),
                        &QRectF::new(0.0, 0.0, size.width(), size.height()),
                        true,
                    );
                    kde::rk_painter_unclip(painter.as_mut());
                }
                self.paint_frame_with(painter, &backend, term, &options, badge, clock);
                return ALL;
            };
            if changed.is_empty() {
                return NOTHING;
            }
            let (origin_x, origin_y) = self.as_ref().text_origin(term.columns(), term.screen_lines());
            let scene = render::Scene {
                geometry: render::Geometry {
                    origin_x,
                    origin_y,
                    cell_width: *self.cell_width(),
                    cell_height: *self.cell_height(),
                    ascent: *self.ascent(),
                    pixel_ratio: *self.pixel_ratio(),
                },
                scheme: &scheme,
                bold_intense: *self.bold_intense(),
                focused: *self.focused(),
                cursor_hidden: *self.cursor_hidden(),
                cursor_fade: *self.cursor_fade(),
                cursor_apart: true,
                hints: self.view.hints(),
                matches: self.view.matches(),
            };
            let screen = term.screen_lines() as i32;
            if kde::rk_collecting() {
                // On the graphics card, the pieces of the lines that changed, and only those:
                // the other lines keep theirs, and nothing there is cleared that a neighbour
                // would have to draw again.
                let mut lines: Vec<i32> = changed.into_iter().filter(|line| (0..screen).contains(line)).collect();
                lines.sort_unstable();
                lines.dedup();
                let (mut paints, mut parts) = (Vec::new(), Vec::new());
                lines_apart(&term, &options, &scene, lines, &mut paints, &mut parts);
                drop(term);
                clock.lap(stats::Time::FrameBuild);
                stats::paint(*self.terminal_id());
                stats::count(stats::Count::LinePaints);
                let dpi = kde::rk_painter_dpi(&painter);
                Glyphs::with(dpi, self.term_font(), &options, |glyphs| {
                    draw_lines(painter.as_mut(), glyphs, &paints, &parts);
                });
                clock.stop(stats::Time::FrameDraw);
                stats::key(*self.terminal_id(), stats::Step::Painted);
                return PAINTED;
            }
            let bands = bands_of(&changed, screen);
            let mut built = Vec::new();
            for band in &bands {
                // With the lines just outside it as well: their glyphs can reach into the band,
                // which is cleared first, and the clip keeps the rest of them out.
                let drawn = (band.start - 1).max(0)..(band.end + 1).min(screen);
                let mut band_paints = Vec::new();
                render::lines_into(&term, &options, &scene, Some(drawn), &mut band_paints);
                built.push((band.clone(), band_paints));
            }
            (built, origin_y)
        };
        clock.lap(stats::Time::FrameBuild);
        stats::paint(*self.terminal_id());
        stats::count(stats::Count::LinePaints);
        let (built, origin_y) = bands;
        let (width, cell_height, opaque) = (self.size().width(), *self.cell_height(), *self.opaque());
        let dpi = kde::rk_painter_dpi(&painter);
        let term_font = self.term_font();
        Glyphs::with(dpi, term_font, &options, |glyphs| {
            painter.as_mut().set_font(&glyphs.fonts.regular);
            for (band, band_paints) in &built {
                let rect = QRectF::new(
                    0.0,
                    origin_y + f64::from(band.start) * cell_height,
                    width,
                    f64::from(band.end - band.start) * cell_height,
                );
                kde::rk_painter_band(painter.as_mut(), &rect, !opaque);
                if opaque {
                    painter.as_mut().fill_rect(&rect, &qcolor(scheme.background));
                }
                // The badge lies under the text, as in a whole frame; the band cuts it.
                if let Some((text, badge)) = badge.as_ref().filter(|(text, _)| !text.is_empty()) {
                    kde::rk_draw_badge(
                        painter.as_mut(),
                        width,
                        &kde::qs(text),
                        &kde::qs(&badge.color),
                        &kde::qs(&badge.family),
                        badge.size,
                        badge.text_only,
                        badge.transparency,
                        term_font,
                        cell_height as i32,
                    );
                }
                draw(painter.as_mut(), glyphs, band_paints);
            }
        });
        kde::rk_painter_unclip(painter.as_mut());
        clock.stop(stats::Time::FrameDraw);
        stats::key(*self.terminal_id(), stats::Step::Painted);
        PAINTED
    }

    /// Whether the frame shows only what the emulator tells changes of: no selection, no
    /// search that highlights, no hints, no badge other than the one the image shows, and the
    /// end of the history.
    fn plain<T>(&self, term: &Term<T>, badge: Option<&str>) -> bool {
        term.selection.is_none()
            && term.grid().display_offset() == 0
            && !view::selection_mode(term)
            && !self.view.highlighting()
            && self.view.matches().is_empty()
            && self.view.hints().is_empty()
            && !*self.url_hints()
            && badge.is_none_or(|text| self.badge_drawn.as_deref() == Some(text))
    }

    /// Paints the cursor into its image, which starts at the cell of the cursor; see
    /// `RkImageItem` in qtbridge.h. Gives the cells it covers, or nothing without a cursor.
    ///
    /// # Safety
    ///
    /// `painter` is null or a painter that stays valid and in place during the call.
    pub unsafe fn paint_cursor(
        self: Pin<&mut Self>,
        painter: *mut qobject::QPainter,
        alone: bool,
        may_keep: bool,
        kept: &mut bool,
    ) -> QRectF {
        let id = *self.terminal_id();
        let painted = std::panic::catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: as the caller promises, passed on.
            unsafe { self.paint_cursor_now(painter, alone, may_keep, kept) }
        }));
        painted.unwrap_or_else(|_| {
            terminal::fail(id);
            QRectF::default()
        })
    }

    /// # Safety
    ///
    /// As for [`Self::paint_cursor`].
    unsafe fn paint_cursor_now(
        mut self: Pin<&mut Self>,
        painter: *mut qobject::QPainter,
        alone: bool,
        may_keep: bool,
        kept: &mut bool,
    ) -> QRectF {
        *kept = false;
        // SAFETY: as the caller promises.
        let Some(painter) = (unsafe { painter.as_mut() }) else {
            return QRectF::default();
        };
        // SAFETY: Qt keeps the painter in place during this call.
        let mut painter = unsafe { Pin::new_unchecked(painter) };
        // A blink or a fade alone is the only paint of this frame; with the frame, it counts there.
        if alone {
            stats::paint(*self.terminal_id());
        }
        let Some(backend) = self.as_ref().backend() else {
            return QRectF::default();
        };
        let options = terminal::options().unwrap_or_default();
        let scheme = colors::active();
        let mut paints = Vec::new();
        let cells = {
            let term = backend.lock();
            let (origin_x, origin_y) = self.as_ref().text_origin(term.columns(), term.screen_lines());
            let scene = render::Scene {
                geometry: render::Geometry {
                    origin_x,
                    origin_y,
                    cell_width: *self.cell_width(),
                    cell_height: *self.cell_height(),
                    ascent: *self.ascent(),
                    pixel_ratio: *self.pixel_ratio(),
                },
                scheme: &scheme,
                bold_intense: *self.bold_intense(),
                focused: *self.focused(),
                cursor_hidden: false,
                cursor_fade: 1.0,
                cursor_apart: true,
                hints: &[],
                matches: &[],
            };
            render::cursor_into(&term, &options, &scene, &mut paints)
        };
        let Some(cells) = cells else {
            self.as_mut().rust_mut().cursor_drawn = None;
            return QRectF::default();
        };
        let paints: Vec<Paint> = paints
            .into_iter()
            .map(|paint| paint.moved(-cells.x, -cells.y))
            .collect();
        let rect = QRectF::new(cells.x, cells.y, cells.width, cells.height);
        // The cursor as it was: its image stays, as while output goes on beside it, or in a
        // blink, where only how much of it shows changes.
        let drawn = (cells, paints, self.cursor_fonts);
        if may_keep && self.cursor_drawn.as_ref() == Some(&drawn) {
            *kept = true;
            return rect;
        }
        let dpi = kde::rk_painter_dpi(&painter);
        Glyphs::with(dpi, self.term_font(), &options, |glyphs| {
            painter.as_mut().set_font(&glyphs.fonts.regular);
            draw(painter.as_mut(), glyphs, &drawn.1);
        });
        self.as_mut().rust_mut().cursor_drawn = Some(drawn);
        rect
    }

    #[allow(clippy::unused_self, reason = "the C++ item calls it on itself")]
    fn gpu_fallback(&self) {
        stats::count(stats::Count::GpuFallbacks);
    }

    #[allow(clippy::unused_self, reason = "the C++ item calls it on itself")]
    fn draws_on_gpu(&self) -> bool {
        terminal::options().is_some_and(|options| options.gpu)
    }

    /// Two cells, which the cursor on a wide character covers.
    pub fn cursor_room(&self) -> QSizeF {
        QSizeF::new(2.0 * *self.cell_width(), *self.cell_height())
    }

    /// How much of the cursor shows: none in the phase of a blink where it is hidden, nor
    /// while the numbers of links show, which it would cover.
    pub fn cursor_opacity(&self) -> f64 {
        if *self.cursor_hidden() || *self.url_hints() {
            0.0
        } else {
            self.cursor_fade().clamp(0.0, 1.0)
        }
    }

    /// Looks for files among the words of the link numbers on a thread of its own, without
    /// the lock of the terminal: on a slow or hanging network drive, a look can take seconds
    /// or never end, and the window, the drawing and the program in the terminal must not
    /// wait for it.
    fn look_for_hint_files(mut self: Pin<&mut Self>, words: Vec<view::HintWord>, backend: Arc<terminal::Backend>) {
        if self.hint_looking.swap(true, Ordering::AcqRel) {
            // Still looking for older words: the next frame after it ends tries again.
            self.as_mut().rust_mut().hint_words.clear();
            return;
        }
        let generation = self.hint_generation + 1;
        self.as_mut().rust_mut().hint_generation = generation;
        let looking = Arc::clone(&self.hint_looking);
        let thread = self.qt_thread();
        let started = std::thread::Builder::new()
            .name("kudari-hints".to_string())
            .spawn(move || {
                let directory = backend.working_directory();
                let deadline = Instant::now() + HINT_FILES_TIME;
                let links = view::hint_links(&words, Some(deadline), |word| {
                    directory
                        .as_deref()
                        .and_then(|directory| view::existing_file(word, directory))
                });
                looking.store(false, Ordering::Release);
                let _ = thread.queue(move |mut item| {
                    if item.hint_generation == generation && *item.url_hints() {
                        item.as_mut().rust_mut().view.set_hints(links);
                    }
                    item.update();
                });
            });
        if started.is_err() {
            self.hint_looking.store(false, Ordering::Release);
        }
    }

    fn paint_frame(self: Pin<&mut Self>, mut painter: Pin<&mut qobject::QPainter>) {
        let Some(backend) = self.as_ref().backend() else {
            let scheme = colors::active();
            // A translucent background comes from the pane behind this item.
            if *self.opaque() {
                let size = self.size();
                fill(
                    painter.as_mut(),
                    &QRectF::new(0.0, 0.0, size.width(), size.height()),
                    scheme.background,
                    u8::MAX,
                );
            }
            return;
        };
        let options = terminal::options().unwrap_or_default();
        // Read before locking the terminal: this looks at the running processes.
        let badge = options
            .badge
            .as_ref()
            .map(|badge| (backend.badge(&badge.format), badge));
        let clock = stats::Stopwatch::start();
        let term = backend.lock();
        self.paint_frame_with(painter, &backend, term, &options, badge, clock);
    }

    /// Paints the whole frame from the terminal, locked already, which it lets go of before
    /// drawing; with the text of the badge, read before the lock.
    fn paint_frame_with(
        mut self: Pin<&mut Self>,
        mut painter: Pin<&mut qobject::QPainter>,
        backend: &Arc<terminal::Backend>,
        term: impl std::ops::Deref<Target = Term<terminal::Proxy>>,
        options: &terminal::Options,
        badge: Option<(String, &kudari_core::options::Badge)>,
        mut clock: stats::Stopwatch,
    ) {
        let scheme = colors::active();
        // On the graphics card, a whole frame builds the pieces of every line.
        let apart = kde::rk_collecting();
        if apart {
            kde::rk_collect_whole();
        }
        // A translucent background comes from the pane behind this item.
        if *self.opaque() {
            let size = self.size();
            fill(
                painter.as_mut(),
                &QRectF::new(0.0, 0.0, size.width(), size.height()),
                scheme.background,
                u8::MAX,
            );
        }
        let options = options.clone();
        let mut paints = PAINTS.take();
        let mut line_parts = Vec::new();
        let fresh_words = {
            let term: &Term<terminal::Proxy> = &term;
            // Only the words under the lock; whether they name files is looked up later.
            let fresh_words = if *self.url_hints() {
                Some(view::hint_words(term)).filter(|words| *words != self.hint_words)
            } else {
                None
            };
            if let Some(words) = &fresh_words {
                // Web addresses at once, the files when the thread has found them.
                let urls = view::hint_links(words, Some(Instant::now()), |_| None);
                let mut item = self.as_mut().rust_mut();
                item.view.set_hints(urls);
                item.hint_words.clone_from(words);
            } else if !*self.url_hints() && !self.hint_words.is_empty() {
                let mut item = self.as_mut().rust_mut();
                item.hint_words.clear();
                item.view.set_hints(Vec::new());
            }
            // The matches of "highlight all" in the text this frame shows: output that came
            // since the last refresh would else be painted with the matches of the text before.
            self.as_mut().rust_mut().view.update_matches(term);
            self.as_mut().follow_output(term);
            let shown = badge.as_ref().map(|(text, _)| text.clone());
            self.as_mut().rust_mut().badge_drawn.clone_from(&shown);
            let plain = self.as_ref().plain(term, shown.as_deref());
            self.as_mut().rust_mut().plain_last = plain;
            let (origin_x, origin_y) = self.as_ref().text_origin(term.columns(), term.screen_lines());
            let scene = render::Scene {
                geometry: render::Geometry {
                    origin_x,
                    origin_y,
                    cell_width: *self.cell_width(),
                    cell_height: *self.cell_height(),
                    ascent: *self.ascent(),
                    pixel_ratio: *self.pixel_ratio(),
                },
                scheme: &scheme,
                bold_intense: *self.bold_intense(),
                focused: *self.focused(),
                cursor_hidden: *self.cursor_hidden(),
                cursor_fade: *self.cursor_fade(),
                // The cursor has an image of its own; see `paint_cursor`.
                cursor_apart: true,
                hints: self.view.hints(),
                matches: self.view.matches(),
            };
            if apart {
                lines_apart(
                    term,
                    &options,
                    &scene,
                    0..term.screen_lines() as i32,
                    &mut paints,
                    &mut line_parts,
                );
            } else {
                render::frame_into(term, &options, &scene, &mut paints);
            }
            #[cfg(feature = "test-hooks")]
            note_matches(*self.terminal_id(), term, self.view.matches());
            fresh_words
        };
        drop(term);
        clock.lap(stats::Time::FrameBuild);
        if let Some(words) = fresh_words {
            self.as_mut().look_for_hint_files(words, Arc::clone(backend));
        }

        let (base, dpi) = (self.term_font().clone(), kde::rk_painter_dpi(&painter));
        Glyphs::with(dpi, &base, &options, |glyphs| {
            painter.as_mut().set_font(&glyphs.fonts.regular);
        });
        if let Some((text, badge)) = badge.filter(|(text, _)| !text.is_empty()) {
            kde::rk_draw_badge(
                painter.as_mut(),
                self.size().width(),
                &kde::qs(&text),
                &kde::qs(&badge.color),
                &kde::qs(&badge.family),
                badge.size,
                badge.text_only,
                badge.transparency,
                self.term_font(),
                *self.cell_height() as i32,
            );
        }
        Glyphs::with(dpi, &base, &options, |glyphs| {
            if apart {
                draw_lines(painter.as_mut(), glyphs, &paints, &line_parts);
            } else {
                draw(painter.as_mut(), glyphs, &paints);
            }
        });
        clock.stop(stats::Time::FrameDraw);
        stats::key(*self.terminal_id(), stats::Step::Painted);
        paints.clear();
        PAINTS.set(paints);
    }
}

thread_local! {
    /// What the last frame on this thread painted, kept so that the next need not allocate
    /// it again. One for all terminals: those of a window paint one after the other on its
    /// render thread, and a buffer for each would hold some MB for every tab.
    static PAINTS: std::cell::Cell<Vec<Paint>> = const { std::cell::Cell::new(Vec::new()) };
}

/// The fonts of a terminal with what drawing makes of them, kept from frame to frame: making
/// a raw font and looking up the glyph of each character across the bridge cost more than
/// the frame of a typed key paints, and a frame of lines does it for each band. Glyphs are
/// grouped by font and color, so that each group takes one call of `QPainter::drawGlyphRun`
/// instead of one `drawText` per cell, which costs a text layout each time; glyphs of one
/// group do not overlap, so their order within it does not matter.
///
/// A raw font belongs to the thread that made it, so these live on the thread that paints,
/// in [`GLYPHS`], and go with it.
struct Glyphs {
    /// What the fonts were made from; other fonts, or another density of pixels, need others.
    key: GlyphKey,
    /// Tells these fonts apart from all others, for the atlas of glyphs on the graphics card.
    id: u64,
    fonts: Fonts,
    /// The fonts of `Fonts::get`, made on first use.
    raw: [Option<cxx::UniquePtr<kde::QRawFont>>; Fonts::SLOTS],
    /// The glyph of each ASCII character in each font, `UNKNOWN` until looked up; 0 when the
    /// font has none.
    ascii: [[u32; 128]; Fonts::SLOTS],
    /// The glyphs of the other characters, as `ascii`.
    other: std::collections::HashMap<(usize, char), u32>,
    /// The fonts that fall in for what the fonts of the terminal lack, as CJK or emoji; a
    /// group names them after those, from `Fonts::SLOTS` on.
    fallback: Vec<cxx::UniquePtr<kde::QRawFont>>,
    /// The texts that are no single glyph of their font, laid out once by font and text: the
    /// glyphs of each font they take, or nothing where `drawText` has to draw them.
    shaped: std::collections::HashMap<(usize, String), Option<Vec<Shaped>>>,
    /// The groups, of which the first `used` hold glyphs; the others keep their memory for the
    /// next ones.
    runs: Vec<Run>,
    used: usize,
    /// The index in `runs` by font and color, as `0xRRGGBB`, for the glyphs drawn next.
    by_key: std::collections::HashMap<(usize, u32), usize>,
}

#[derive(PartialEq)]
struct GlyphKey {
    font: QFont,
    anti_alias: bool,
    hinting: bool,
    emoji_font: String,
    dpi: i32,
}

/// The glyphs that a text takes from one font, and their places from the point on the
/// baseline where it starts.
struct Shaped {
    font: usize,
    glyphs: Vec<u32>,
    places: Vec<(f64, f64)>,
}

struct Run {
    /// The font: `slot` of `Fonts::get`, or a fallback font after them.
    font: usize,
    color: Rgb,
    glyphs: Vec<u32>,
    positions: Vec<QPointF>,
}

thread_local! {
    /// The fonts of the last terminals that painted on this thread, the latest first: the
    /// terminals of a window can differ in their font or its size.
    static GLYPHS: std::cell::RefCell<Vec<Glyphs>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Glyphs {
    /// A glyph not looked up yet.
    const UNKNOWN: u32 = u32::MAX;
    /// How many terminals with different fonts keep theirs on a thread.
    const KEPT: usize = 4;
    /// More groups than this are not kept for the next frame, nor more glyphs of characters
    /// beyond ASCII: a program with many colors or characters must not let them grow for good.
    const MOST_RUNS: usize = 1024;
    const MOST_OTHER: usize = 65_536;
    const MOST_SHAPED: usize = 16_384;

    /// Gives `work` the fonts for `base` with the options of the view, as they draw on a
    /// device of `dpi`, from `kde::rk_painter_dpi`.
    fn with<R>(dpi: i32, base: &QFont, view: &terminal::Options, work: impl FnOnce(&mut Self) -> R) -> R {
        let key = GlyphKey {
            font: base.clone(),
            anti_alias: view.anti_alias,
            hinting: view.hinting,
            emoji_font: view.emoji_font.clone(),
            dpi,
        };
        GLYPHS.with_borrow_mut(|kept| {
            if let Some(found) = kept.iter().position(|glyphs| glyphs.key == key) {
                if let Some(latest) = kept.get_mut(..=found) {
                    latest.rotate_right(1);
                }
            } else {
                kept.insert(0, Self::new(key, view));
                kept.truncate(Self::KEPT);
            }
            match kept.first_mut() {
                Some(glyphs) => work(glyphs),
                None => unreachable!("a font was just kept"),
            }
        })
    }

    fn new(key: GlyphKey, view: &terminal::Options) -> Self {
        /// The fonts made so far.
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self {
            fonts: Fonts::new(&key.font, view),
            key,
            id: MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            raw: Default::default(),
            ascii: [[Self::UNKNOWN; 128]; Fonts::SLOTS],
            other: std::collections::HashMap::new(),
            fallback: Vec::new(),
            shaped: std::collections::HashMap::new(),
            runs: Vec::new(),
            used: 0,
            by_key: std::collections::HashMap::new(),
        }
    }

    /// Adds the glyphs of `text` at a point on its baseline: a character of the font at once,
    /// anything else as laid out once, with the fonts that fall in for what the font lacks.
    /// False where neither works, and `drawText` has to draw it.
    fn add(&mut self, painter: &qobject::QPainter, slot: usize, text: &str, (x, y): (f64, f64), color: Rgb) -> bool {
        if let Some(glyph) = self.glyph(painter, slot, text) {
            self.push(slot, color, glyph, (x, y));
            return true;
        }
        let key = (slot, text.to_string());
        if !self.shaped.contains_key(&key) {
            if self.shaped.len() >= Self::MOST_SHAPED {
                self.shaped.clear();
            }
            let shaped = self.shape(painter, slot, text);
            self.shaped.insert(key.clone(), shaped);
        }
        let Some(Some(pieces)) = self.shaped.remove(&key) else {
            return false;
        };
        for piece in &pieces {
            for (glyph, (dx, dy)) in piece.glyphs.iter().zip(&piece.places) {
                self.push(piece.font, color, *glyph, (x + dx, y + dy));
            }
        }
        self.shaped.insert(key, Some(pieces));
        true
    }

    /// The glyph of `text` in the font of `slot` where it is one character that the font has.
    fn glyph(&mut self, painter: &qobject::QPainter, slot: usize, text: &str) -> Option<u32> {
        let mut characters = text.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return None;
        };
        let fonts = &self.fonts;
        let raw = self
            .raw
            .get_mut(slot)?
            .get_or_insert_with(|| kde::rk_raw_font(painter, fonts.get(slot)))
            .as_ref()?;
        let ascii = self
            .ascii
            .get_mut(slot)
            .and_then(|table| table.get_mut(character as usize));
        let known = if let Some(known) = ascii {
            known
        } else {
            if self.other.len() >= Self::MOST_OTHER {
                self.other.clear();
            }
            self.other.entry((slot, character)).or_insert(Self::UNKNOWN)
        };
        if *known == Self::UNKNOWN {
            *known = kde::rk_glyph_index(raw, character.into());
        }
        Some(*known).filter(|glyph| *glyph != 0)
    }

    /// Lays `text` out in the font of `slot`, as `drawText` would, and names the fonts it
    /// takes; nothing where that gives no glyphs.
    fn shape(&mut self, painter: &qobject::QPainter, slot: usize, text: &str) -> Option<Vec<Shaped>> {
        let shaped = kde::rk_shape(painter, self.fonts.get(slot), &kde::qs(text));
        let shaped = shaped.as_ref()?;
        let mut pieces = Vec::new();
        for run in 0..kde::rk_shaped_runs(shaped) {
            let raw = kde::rk_shaped_font(shaped, run);
            let font = self.font_index(painter, raw)?;
            let glyphs = kde::rk_shaped_glyphs(shaped, run);
            let places: Vec<(f64, f64)> = kde::rk_shaped_places(shaped, run)
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| (x, y))
                .collect();
            if glyphs.len() != places.len() || glyphs.contains(&0) {
                return None;
            }
            pieces.push(Shaped { font, glyphs, places });
        }
        Some(pieces).filter(|pieces| !pieces.is_empty())
    }

    /// The number of a font among those of the terminal and the fallback fonts, adding it.
    fn font_index(&mut self, painter: &qobject::QPainter, raw: cxx::UniquePtr<kde::QRawFont>) -> Option<usize> {
        let found = raw.as_ref()?;
        for slot in 0..Fonts::SLOTS {
            let fonts = &self.fonts;
            let own = self
                .raw
                .get_mut(slot)?
                .get_or_insert_with(|| kde::rk_raw_font(painter, fonts.get(slot)));
            if own.as_ref().is_some_and(|own| kde::rk_same_raw_font(own, found)) {
                return Some(slot);
            }
        }
        if let Some(index) = self
            .fallback
            .iter()
            .position(|known| known.as_ref().is_some_and(|known| kde::rk_same_raw_font(known, found)))
        {
            return Some(Fonts::SLOTS + index);
        }
        self.fallback.push(raw);
        Some(Fonts::SLOTS + self.fallback.len() - 1)
    }

    /// Tells a font of these, by its number in a group, apart from all fonts of the item.
    fn font_key(&self, font: usize) -> u64 {
        Self::key_of(self.id, font)
    }

    fn key_of(id: u64, font: usize) -> u64 {
        (id << 16) | (u64::try_from(font).unwrap_or(u64::MAX) & 0xffff)
    }

    /// Adds a glyph to the group of its font and color.
    fn push(&mut self, font: usize, color: Rgb, glyph: u32, (x, y): (f64, f64)) {
        let key = (font, u32::from_be_bytes([0, color.r, color.g, color.b]));
        let index = if let Some(&index) = self.by_key.get(&key) {
            index
        } else {
            let index = self.used;
            if let Some(run) = self.runs.get_mut(index) {
                run.font = font;
                run.color = color;
            } else {
                self.runs.push(Run {
                    font,
                    color,
                    glyphs: Vec::new(),
                    positions: Vec::new(),
                });
            }
            self.used += 1;
            self.by_key.insert(key, index);
            index
        };
        if let Some(run) = self.runs.get_mut(index) {
            run.glyphs.push(glyph);
            run.positions.push(QPointF::new(x, y));
        }
    }

    /// Draws the glyphs so far and empties the groups, in the order of their first glyph,
    /// which keeps the drawing the same from frame to frame.
    fn draw(&mut self, mut painter: Pin<&mut qobject::QPainter>) {
        for run in self.runs.iter_mut().take(self.used) {
            let font = match run.font.checked_sub(Fonts::SLOTS) {
                Some(fallback) => self.fallback.get(fallback),
                None => self.raw.get(run.font).and_then(Option::as_ref),
            };
            if let Some(font) = font.and_then(|font| font.as_ref()) {
                if kde::rk_collect_glyphs(
                    Self::key_of(self.id, run.font),
                    font,
                    argb(run.color, u8::MAX),
                    &run.glyphs,
                    &run.positions,
                ) {
                    stats::count(stats::Count::GpuRuns);
                } else {
                    kde::rk_draw_glyphs(painter.as_mut(), font, &qcolor(run.color), &run.glyphs, &run.positions);
                }
            }
            run.glyphs.clear();
            run.positions.clear();
        }
        self.used = 0;
        self.by_key.clear();
        self.runs.truncate(Self::MOST_RUNS);
    }
}

struct Fonts {
    emoji: Option<QFont>,
    regular: QFont,
    bold: QFont,
    italic: QFont,
    bold_italic: QFont,
}

impl Fonts {
    fn new(base: &QFont, view: &terminal::Options) -> Self {
        let variant = |bold: bool, italic: bool| {
            let mut font = base.clone();
            kde::rk_font_rendering(&mut font, view.anti_alias, view.hinting);
            font.set_bold(bold);
            font.set_italic(italic);
            font
        };
        let emoji = (!view.emoji_font.is_empty()).then(|| {
            let mut font = variant(false, false);
            kde::rk_font_family(&mut font, &kde::qs(&view.emoji_font));
            font
        });
        Self {
            emoji,
            regular: variant(false, false),
            bold: variant(true, false),
            italic: variant(false, true),
            bold_italic: variant(true, true),
        }
    }

    /// How many fonts `get` tells apart.
    const SLOTS: usize = 5;

    /// The number of the font for `style`, for `get`.
    fn slot(&self, style: FontStyle) -> usize {
        if style.emoji && self.emoji.is_some() {
            4
        } else {
            usize::from(style.bold) + 2 * usize::from(style.italic)
        }
    }

    fn get(&self, slot: usize) -> &QFont {
        match slot {
            1 => &self.bold,
            2 => &self.italic,
            3 => &self.bold_italic,
            4 => self.emoji.as_ref().unwrap_or(&self.regular),
            _ => &self.regular,
        }
    }
}

/// The lines of the screen to paint again for the lines that changed: each with a line on
/// each side, for glyphs and lines that reach over, joined where they touch.
fn bands_of(changed: &[i32], lines: i32) -> Vec<std::ops::Range<i32>> {
    let mut sorted: Vec<i32> = changed
        .iter()
        .copied()
        .filter(|line| (0..lines).contains(line))
        .collect();
    sorted.sort_unstable();
    let mut bands: Vec<std::ops::Range<i32>> = Vec::new();
    for line in sorted {
        let band = (line - 1).max(0)..(line + 2).min(lines);
        match bands.last_mut() {
            Some(last) if band.start <= last.end => last.end = last.end.max(band.end),
            _ => bands.push(band),
        }
    }
    bands
}

/// What a refresh reads from the terminal for the properties of the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Read {
    history: usize,
    lines: usize,
    offset: usize,
    cursor: Point,
    /// Blinking and fading would only redraw the same frame while the cursor is hidden by
    /// the program or below the screen, many times a second for the fading one.
    blinks: bool,
    selection_mode: bool,
}

impl Read {
    fn of<T: EventListener>(term: &Term<T>) -> Self {
        Self {
            history: term.grid().history_size(),
            lines: term.screen_lines(),
            offset: term.grid().display_offset(),
            cursor: term.grid().cursor.point,
            blinks: term.cursor_style().blinking && render::cursor_on_screen(term),
            selection_mode: view::selection_mode(term),
        }
    }
}

fn qcolor(rgb: Rgb) -> QColor {
    QColor::from_rgb(rgb.r.into(), rgb.g.into(), rgb.b.into())
}

/// For the GUI test: the next frame of a terminal panics, to show that it breaks only that
/// terminal.
#[cfg(feature = "test-hooks")]
static PANIC_NEXT_PAINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets the next frame a terminal paints panic; see [`PANIC_NEXT_PAINT`].
#[cfg(feature = "test-hooks")]
pub fn panic_next_paint() {
    PANIC_NEXT_PAINT.store(true, std::sync::atomic::Ordering::Release);
}

#[cfg(feature = "test-hooks")]
fn panic_when_asked() {
    assert!(
        !PANIC_NEXT_PAINT.swap(false, std::sync::atomic::Ordering::AcqRel),
        "the GUI test asked for a panic while painting"
    );
}

/// For the GUI test: draw every text with `drawText` of its own instead of in runs of
/// glyphs, as a reference to compare the runs with.
#[cfg(feature = "test-hooks")]
static REFERENCE_DRAWING: AtomicBool = AtomicBool::new(false);

/// Draws the frames that follow as the reference of the GUI test, or as usual again.
#[cfg(feature = "test-hooks")]
pub fn set_reference_drawing(reference: bool) {
    REFERENCE_DRAWING.store(reference, Ordering::Relaxed);
}

/// For the GUI test: milliseconds that each refresh waits at its end, so that output comes
/// between a refresh and the paint of its frame, as on a busy computer where another thread
/// paints.
#[cfg(feature = "test-hooks")]
static REFRESH_DELAY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lets each refresh that follows wait that many milliseconds at its end.
#[cfg(feature = "test-hooks")]
pub fn set_refresh_delay(milliseconds: u64) {
    REFRESH_DELAY.store(milliseconds, Ordering::Relaxed);
}

#[cfg(feature = "test-hooks")]
fn slow_refresh() {
    let milliseconds = REFRESH_DELAY.load(Ordering::Relaxed);
    if milliseconds > 0 {
        std::thread::sleep(Duration::from_millis(milliseconds));
    }
}

/// For the GUI test: the text under each match that the last frame of each terminal showed.
#[cfg(feature = "test-hooks")]
static MATCHED: std::sync::Mutex<Vec<(i32, String)>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "test-hooks")]
fn note_matches<T>(terminal: i32, term: &Term<T>, matches: &[alacritty_terminal::term::search::Match]) {
    let text = matches
        .iter()
        .map(|found| view::text_between(term, *found.start(), *found.end()))
        .collect::<Vec<_>>()
        .join("\n");
    let mut matched = MATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    matched.retain(|(other, _)| *other != terminal);
    matched.push((terminal, text));
}

/// The text under each match that the last frame of the terminal showed, a line each.
#[cfg(feature = "test-hooks")]
pub fn matched_text(terminal: i32) -> String {
    MATCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(other, _)| *other == terminal)
        .map_or_else(String::new, |(_, text)| text.clone())
}

fn reference_drawing() -> bool {
    #[cfg(feature = "test-hooks")]
    return REFERENCE_DRAWING.load(Ordering::Relaxed);
    #[cfg(not(feature = "test-hooks"))]
    false
}

/// Fills a rectangle of the frame: on the graphics card where the frame is drawn there, else
/// into the image.
fn fill(mut painter: Pin<&mut qobject::QPainter>, rect: &QRectF, color: Rgb, alpha: u8) {
    if kde::rk_collect_fill(rect, argb(color, alpha)) {
        stats::count(stats::Count::GpuFills);
    } else {
        let mut color = qcolor(color);
        if alpha < u8::MAX {
            color.set_alpha_f(f32::from(alpha) / 255.0);
        }
        painter.as_mut().fill_rect(rect, &color);
    }
}

/// A color as `0xAARRGGBB`, as the graphics card takes it.
fn argb(color: Rgb, alpha: u8) -> u32 {
    u32::from_be_bytes([alpha, color.r, color.g, color.b])
}

/// Where the paints of a line of the screen lie among those of a frame on the graphics card,
/// and its parts: what lies under its glyphs, its glyphs, and what lies over them.
struct LinePaints {
    line: i32,
    start: usize,
    glyphs: usize,
    over: usize,
    end: usize,
}

/// The paints of each of `lines`, each line on its own and one after the other in `out`, for a
/// frame on the graphics card that keeps the pieces of each line.
fn lines_apart(
    term: &Term<terminal::Proxy>,
    options: &terminal::Options,
    scene: &render::Scene,
    lines: impl IntoIterator<Item = i32>,
    out: &mut Vec<Paint>,
    parts: &mut Vec<LinePaints>,
) {
    out.clear();
    parts.clear();
    let mut line_paints = Vec::new();
    for line in lines {
        let found = render::lines_into(term, options, scene, Some(line..line + 1), &mut line_paints);
        let start = out.len();
        out.append(&mut line_paints);
        parts.push(LinePaints {
            line,
            start,
            glyphs: start + found.glyphs,
            over: start + found.over,
            end: out.len(),
        });
    }
}

/// Draws the paints of each line into its pieces of the frame on the graphics card.
fn draw_lines(mut painter: Pin<&mut qobject::QPainter>, glyphs: &mut Glyphs, paints: &[Paint], parts: &[LinePaints]) {
    for part in parts {
        for (piece, range) in [
            (0, part.start..part.glyphs),
            (1, part.glyphs..part.over),
            (2, part.over..part.end),
        ] {
            kde::rk_collect_line(part.line, piece);
            if let Some(paints) = paints.get(range) {
                draw(painter.as_mut(), glyphs, paints);
            }
        }
    }
    kde::rk_collect_line(-1, 0);
}

/// Draws the paints of a frame or of the cursor with the fonts of the terminal.
fn draw(mut painter: Pin<&mut qobject::QPainter>, glyphs: &mut Glyphs, paints: &[Paint]) {
    for paint in paints {
        match paint {
            Paint::Fill(rect, color) => {
                // What comes before a fill stays under it.
                glyphs.draw(painter.as_mut());
                let rect = QRectF::new(rect.x, rect.y, rect.width, rect.height);
                fill(painter.as_mut(), &rect, *color, u8::MAX);
            }
            Paint::Shade(rect, color, alpha) => {
                glyphs.draw(painter.as_mut());
                let rect = QRectF::new(rect.x, rect.y, rect.width, rect.height);
                fill(painter.as_mut(), &rect, *color, *alpha);
            }
            Paint::Text {
                x,
                y,
                text,
                color,
                font,
            } => {
                let slot = glyphs.fonts.slot(*font);
                if reference_drawing() || !glyphs.add(&painter, slot, text.as_str(), (*x, *y), *color) {
                    // On the graphics card, as a tile of its own.
                    let (position, text) = (QPointF::new(*x, *y), QString::from(text.as_str()));
                    if kde::rk_collect_text(
                        glyphs.font_key(slot),
                        glyphs.fonts.get(slot),
                        &text,
                        &position,
                        argb(*color, u8::MAX),
                    ) {
                        stats::count(stats::Count::GpuTexts);
                        continue;
                    }
                    painter.as_mut().set_font(glyphs.fonts.get(slot));
                    painter.as_mut().set_pen(&QPen::from(&qcolor(*color)));
                    kde::rk_draw_text(painter.as_mut(), &position, &text);
                }
            }
        }
    }
    glyphs.draw(painter.as_mut());
}

#[cfg(test)]
mod tests {
    use cxx_qt_lib::{QList, QString, QUrl};

    use super::*;

    #[test]
    fn changed_lines_paint_with_a_line_on_each_side_joined_where_they_touch() {
        assert_eq!(bands_of(&[5], 24), vec![4..7]);
        // Lines two apart touch with their neighbours; the edges of the screen stay inside.
        assert_eq!(bands_of(&[9, 0, 7, 23, 7], 24), vec![0..2, 6..11, 22..24]);
        // Lines that the emulator tells outside the screen paint nothing.
        assert_eq!(bands_of(&[30], 24), Vec::<std::ops::Range<i32>>::new());
    }

    fn urls(addresses: &[&str]) -> QList<QUrl> {
        let mut list = QList::default();
        for address in addresses {
            list.append(QUrl::from(&QString::from(*address)));
        }
        list
    }

    #[test]
    fn dropped_files_become_the_paths_of_the_platform() {
        // From Dolphin, with a space in the name.
        assert_eq!(
            local_paths_of(&urls(&["file:///home/me/a%20b.txt", "file:///tmp/c"]), false),
            "/home/me/a b.txt\n/tmp/c"
        );
        // A share keeps its server; an address stays as it is.
        assert_eq!(
            local_paths_of(&urls(&["file://server/share/a.txt"]), true),
            "\\\\server\\share\\a.txt"
        );
        assert_eq!(local_paths_of(&urls(&["https://kde.org/"]), false), "https://kde.org/");
    }

    /// From the Explorer: Qt gives `C:/…` there, without the slash in front of it on Linux.
    #[test]
    #[cfg(windows)]
    fn dropped_files_on_windows_get_a_drive() {
        assert_eq!(
            local_paths_of(&urls(&["file:///C:/Users/me/a.txt"]), true),
            "C:\\Users\\me\\a.txt"
        );
    }

    #[test]
    fn a_name_with_a_line_break_is_left_out_and_not_split() {
        assert_eq!(
            local_paths_of(&urls(&["file:///tmp/one%0Atwo", "file:///tmp/three"]), false),
            "/tmp/three"
        );
    }
}
