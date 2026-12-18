// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// What the front ends need of Qt itself, for `src/qt.rs`.
#pragma once

#include <QColor>
#include <QElapsedTimer>
#include <QGlyphRun>
#include <QImage>
#include <QPainter>
#include <QPoint>
#include <QPointF>
#include <QQuickItem>
#include <QRawFont>
#include <QRectF>
#include <QString>
#include <QTimer>

#include <array>
#include <cstdint>
#include <memory>

#include "rust/cxx.h"

class QFont;
class QInputMethodEvent;
class QPainter;

/// Generic, so that cxx can bind it to the concrete item type.
template<typename Item>
void rk_enable_input_method(Item *item)
{
    item->setFlag(QQuickItem::ItemAcceptsInputMethod, true);
}

QString rk_input_commit_string(const QInputMethodEvent *event);
QString rk_input_preedit_string(const QInputMethodEvent *event);

void rk_clipboard_set(const QString &text, bool selection);
QString rk_clipboard_get(bool selection);
void rk_clipboard_set_rich(const QString &text, const QString &html);
bool rk_application_has_focus();
QString rk_system_fonts_json();
QString rk_fixed_fonts();
void rk_draw_badge(QPainter &painter,
                   double width,
                   const QString &text,
                   const QString &color,
                   const QString &family,
                   int size,
                   bool textOnly,
                   int transparency,
                   const QFont &terminalFont,
                   int cellHeight);
void rk_font_rendering(QFont &font, bool antiAlias, bool hinting);
/// Takes a fill while a frame is drawn on the graphics card, in a color as `0xAARRGGBB`, as the
/// colors of the others; false otherwise, and the painter has to fill it.
bool rk_collect_fill(const QRectF &rect, std::uint32_t argb);
/// Whether a frame for the graphics card is collected now.
bool rk_collecting();
/// The frame collected now is a whole one: it builds the pieces of every line.
void rk_collect_whole();
/// What is collected from now on goes to the piece `part` of the line `line`: what lies under
/// its glyphs (0), its glyphs (1) or what lies over them (2); nowhere for a line below 0.
void rk_collect_line(std::int32_t line, std::uint8_t part);
/// Takes glyphs while a frame is drawn on the graphics card, as `rk_draw_glyphs` draws them;
/// false otherwise, and the painter has to draw them. `key` tells the font apart from the
/// other fonts the item draws with. `behind` has the color under each, as `0xffRRGGBB`, or 0
/// where that is not opaque.
/// Takes a text while a frame is drawn on the graphics card, as `QPainter::drawText` draws it
/// from a point on the baseline, over the color `behind`; false otherwise.
bool rk_collect_text(std::uint64_t key, const QFont &font, const QString &text, const QPointF &position, std::uint32_t argb, std::uint32_t behind);
bool rk_collect_glyphs(std::uint64_t key,
                       const QRawFont &font,
                       std::uint32_t argb,
                       rust::Slice<const std::uint32_t> glyphs,
                       rust::Slice<const QPointF> positions,
                       rust::Slice<const std::uint32_t> behind);

/// The badge of a frame on the graphics card: drawn into an image of its own, cut to its
/// pixels, which lies between the background and the cells, and drawn anew only when what it
/// is drawn from changes.
struct RkBadge {
    /// What it was drawn from, and where it lies in pixels of the device.
    QString key;
    QImage image;
    QRect place;
    /// Drawn anew for this frame.
    bool fresh = false;
};

/// An item that paints into an image of its own and shows it as a texture: the base of the
/// terminal. Its image has the format that text draws fastest into and that most graphics
/// drivers take as it is, so no frame is converted or copied on its way to the screen, as
/// they are with QQuickPaintedItem. An item without a size keeps neither image nor texture.
///
/// The cursor has a small image of its own over that of the item: blinking and fading only
/// change how much of it shows, and a change of the cursor alone paints only its cells.
class RkImageItem : public QQuickItem
{
public:
    explicit RkImageItem(QQuickItem *parent = nullptr);

    /// Paints a frame; the painter draws into the image of the item, in logical pixels.
    virtual void paint(QPainter *painter) = 0;
    /// Paints the cursor, in the logical pixels of the item, into an image as large as
    /// `cursorRoom`, starting at its corner; gives the rectangle of the item that it covers,
    /// or an empty one without a cursor. `alone` tells that the frame was not painted with it.
    /// Where `mayKeep` allows it and the cursor looks as last time, it paints nothing and sets
    /// `kept`: the texture it has stays.
    virtual QRectF paintCursor(QPainter *painter, bool alone, bool mayKeep, bool &kept) = 0;
    /// The logical size that the cursor of any cell fits in.
    virtual QSizeF cursorRoom() const = 0;
    /// How much of the cursor shows, from 0 to 1.
    virtual double cursorOpacity() const = 0;
    /// Whether the frame is drawn on the graphics card where Qt Quick draws through its RHI:
    /// its fills and glyphs as geometry, the glyphs from an atlas that holds each once. A
    /// frame with something that only the painter draws is painted into the image instead.
    virtual bool drawsOnGpu() const = 0;
    /// A frame for the graphics card had something that only the painter draws, or did not
    /// fit in the atlas, and was painted instead.
    virtual void gpuFallback() const = 0;
    /// Whether every frame covers all of the item: it is then neither cleared before nor
    /// blended with what lies behind it.
    void setOpaquePainting(bool opaque);
    /// Paints the frame and the cursor again.
    void updateContent();
    /// Paints only the cursor again, or only shows more or less of it.
    void updateCursor();
    /// Paints the lines that changed again, into the image as it is; see `paintLines`.
    void updateLines();
    /// What `paintLines` did: nothing, the lines that changed, nothing as the item has to paint
    /// the whole frame, or the whole frame itself.
    enum PaintedLines { NoLines = 0, SomeLines = 1, WholeFrame = 2, AllLines = 3 };
    /// Paints the lines that changed since the last frame into the image of the item, which
    /// holds that frame, each within a band of `rk_painter_band`; gives `WholeFrame` where it
    /// cannot tell them, and the item then paints all of it with `paint`.
    virtual int paintLines(QPainter *painter) = 0;

    // What screen readers read of the terminal: the lines on the screen as text, a line of
    // text for each, with offsets in the units of `QString`; see crates/core/src/screen_text.rs.
    virtual QString accessibleText() const = 0;
    /// The offset of the cursor in that text, or -1 where the view does not show it.
    virtual int accessibleCursor() const = 0;
    /// The offsets of the start and the end of the selection, or -1 and -1.
    virtual QPoint accessibleSelection() const = 0;
    /// The cell of the character at an offset, in item coordinates.
    virtual QRectF accessibleCharacterRect(int offset) const = 0;
    /// The offset of the character at a point of the item, or -1.
    virtual int accessibleOffsetAt(const QPointF &point) const = 0;
    /// The output since the last call, for screen readers to say, or nothing; with `restart`,
    /// only notes where the cursor is. See crates/core/src/new_output.rs.
    virtual QString accessibleNewOutput(bool restart) const = 0;

protected:
    QSGNode *updatePaintNode(QSGNode *node, UpdatePaintNodeData *data) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void releaseResources() override;

private:
    /// Tells screen readers where the cursor went, once the output that moved it is in; only
    /// while one listens.
    void announceSoon(bool output);
    void announce();
    /// Tells screen readers what output came, after a pause in it or at least once a second.
    void announceOutput();

    QImage m_image;
    QImage m_cursor;
    /// The offset of the cursor that screen readers heard last, and whether `announce` comes.
    int m_announcedCursor = -1;
    bool m_announcing = false;
    /// Waits for a pause in the output, since the first output not announced yet.
    QTimer m_outputPause;
    QElapsedTimer m_outputWaiting;
    /// Whether the terminal noted where its cursor was for the output to come: since it took
    /// the focus while a screen reader listened.
    bool m_outputMarked = false;
    bool m_opaque = false;
    bool m_contentDirty = true;
    bool m_linesDirty = false;
    /// Whether frames are drawn on the graphics card, and whether the last one was.
    bool m_gpu = false;
    bool m_shownOnGpu = false;
    /// The size in pixels of the device of the frame shown.
    QSize m_shownSize;
    /// What the painter of a frame on the graphics card paints on: the fonts take its density
    /// of pixels, and it holds nothing.
    QImage m_probe;
    RkBadge m_badge;
};
std::unique_ptr<QRawFont> rk_raw_font(const QFont &font, int dpi);
std::array<double, 3> rk_font_measures(const QFont &font);
/// A text laid out once, for `rk_shape`.
struct RkShaped {
    QList<QGlyphRun> runs;
};
std::unique_ptr<RkShaped> rk_shape(const QFont &font, int dpi, const QString &text);
std::size_t rk_shaped_runs(const RkShaped &shaped);
std::unique_ptr<QRawFont> rk_shaped_font(const RkShaped &shaped, std::size_t run);
rust::Vec<std::uint32_t> rk_shaped_glyphs(const RkShaped &shaped, std::size_t run);
rust::Vec<double> rk_shaped_places(const RkShaped &shaped, std::size_t run);
bool rk_same_raw_font(const QRawFont &one, const QRawFont &other);
int rk_painter_dpi(const QPainter &painter);
std::uint32_t rk_glyph_index(const QRawFont &font, std::uint32_t character);
void rk_draw_glyphs(QPainter &painter,
                    const QRawFont &font,
                    const QColor &color,
                    rust::Slice<const std::uint32_t> glyphs,
                    rust::Slice<const QPointF> positions);
void rk_draw_text(QPainter &painter, const QPointF &position, const QString &text);
/// Lets the painter draw only within `band`, and clears that band to transparent first if
/// `clear`; `rk_painter_unclip` lets it draw everywhere again.
void rk_painter_band(QPainter &painter, const QRectF &band, bool clear);
void rk_painter_unclip(QPainter &painter);
void rk_font_family(QFont &font, const QString &family);
QString rk_color_from_text(const QString &text);
void rk_ask_save_file(int terminal, int purpose, const QString &suggestion);
void rk_print_text(const QString &text);
void rk_ask_history_lines(int terminal, int current, const QString &title, const QString &label, double lineBytes, const QString &estimate, const QString &ok, const QString &cancel);

/// For the GUI test: paints each terminal that shows anew, as a frame with its cursor over
/// it, to `<path>-<terminal>.png`, and saves what the window shows in its place to
/// `<path>-<terminal>-shown.png`. Nothing without the test hooks.
void rk_test_paint_terminals(const QString &path);
QString rk_screen_names();
QString rk_pointer_screen();
QString rk_primary_screen();
QString rk_screen_available_size(const QString &name);
QString rk_palette_colors();
void rk_open_url_with_qt(const QString &url);
QString rk_ui_languages();
void rk_release_when_hidden();
void rk_release_after(int milliseconds);
QString rk_key_sequence_text(int key, int modifiers);
int rk_base_key(int key, int modifiers, int scanCode, const QString &text);
QString rk_native_key_sequence(const QString &portable);
