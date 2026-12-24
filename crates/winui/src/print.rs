// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Prints the output of a terminal, with the dialog of Windows. GDI writes the pages, as every printer
//! understands it, and finds the characters that the font lacks in others.

use std::iter;

use kudari_core::paper::{Page, Paper, SIZE, lines};
use windows_sys::Win32::Foundation::{GlobalFree, SIZE as Extent};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteDC, DeleteObject, FF_MODERN, FIXED_PITCH, GetDeviceCaps, GetTextExtentExPointW, HDC,
    HFONT, HORZRES, LOGFONTW, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH,
    SelectObject, SetTextAlign, TA_BASELINE, TextOutW, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows_sys::Win32::UI::Controls::Dialogs::{
    PD_ALLPAGES, PD_NOCURRENTPAGE, PD_NOPAGENUMS, PD_NOSELECTION, PD_RESULT_PRINT, PD_RETURNDC,
    PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGEXW, PrintDlgExW, START_PAGE_GENERAL,
};

use crate::system::{Handle, wide};

/// The points of an inch, and its millimeters.
const POINTS: f32 = 72.0;
const MILLIMETERS: f64 = 25.4;

/// More units of a text than any line on paper has, as GDI takes no text of any length.
const MOST: usize = 4096;

/// What a printer draws on.
pub struct Printer(HDC);

impl Drop for Printer {
    fn drop(&mut self) {
        // SAFETY: nothing else has it.
        unsafe { DeleteDC(self.0) };
    }
}

/// Asks for a printer, on the thread that calls, and gives none if the user gave up. The driver
/// takes care of the copies.
pub fn ask(owner: Handle) -> Result<Option<Printer>, String> {
    let mut question = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: owner.handle(),
        Flags: PD_ALLPAGES
            | PD_RETURNDC
            | PD_NOPAGENUMS
            | PD_NOSELECTION
            | PD_NOCURRENTPAGE
            | PD_USEDEVMODECOPIESANDCOLLATE,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    // SAFETY: the question outlives the call.
    let result = unsafe { PrintDlgExW(&raw mut question) };
    let printer = (!question.hDC.is_null()).then(|| Printer(question.hDC));
    for memory in [question.hDevMode, question.hDevNames] {
        if !memory.is_null() {
            // SAFETY: the dialog left it to its caller, and nothing uses it any more.
            unsafe { GlobalFree(memory) };
        }
    }
    if result < 0 {
        return Err(format!("the dialog failed with {result:#010x}"));
    }
    Ok(printer.filter(|_| question.dwResultAction == PD_RESULT_PRINT))
}

/// A font of a printer.
struct Font(HFONT);

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: no printer has it selected any more, or it goes with that.
        unsafe { DeleteObject(self.0) };
    }
}

/// The sheet and what is on it, in the dots of the printer.
struct Sheet {
    page: Page,
    /// The dots of a point, across and down.
    dots: (f32, f32),
    /// Where the part begins that the printer reaches, from which it counts.
    corner: (i32, i32),
}

impl Sheet {
    fn new(printer: &Printer) -> Self {
        // SAFETY: only reads numbers of the printer.
        let number = |index: i32| unsafe { GetDeviceCaps(printer.0, index) };
        let (across, down) = (number(LOGPIXELSX as i32), number(LOGPIXELSY as i32));
        let (width, height) = (number(PHYSICALWIDTH as i32), number(PHYSICALHEIGHT as i32));
        let corner = (number(PHYSICALOFFSETX as i32), number(PHYSICALOFFSETY as i32));
        let size = |dots: i32, inch: i32| f64::from(dots.max(0)) / f64::from(inch.max(1)) * MILLIMETERS;
        let paper = Paper {
            width: size(width, across),
            height: size(height, down),
            margins: [
                size(corner.1, down),
                size(width - corner.0 - number(HORZRES as i32), across),
                size(height - corner.1 - number(VERTRES as i32), down),
                size(corner.0, across),
            ],
        };
        Self {
            page: paper.page(),
            dots: (across.max(1) as f32 / POINTS, down.max(1) as f32 / POINTS),
            corner,
        }
    }

    /// How many dots a line can be wide.
    fn width(&self) -> i32 {
        (self.page.inner * self.dots.0) as i32
    }
}

/// The font for terminals, in the size of the text on paper.
fn font(sheet: &Sheet) -> Font {
    let mut wanted = LOGFONTW {
        lfHeight: -((SIZE * sheet.dots.1).round() as i32),
        lfPitchAndFamily: FIXED_PITCH | FF_MODERN,
        ..Default::default()
    };
    for (place, unit) in wanted.lfFaceName.iter_mut().zip("Consolas".encode_utf16()) {
        *place = unit;
    }
    // SAFETY: the description outlives the call.
    Font(unsafe { CreateFontIndirectW(&raw const wanted) })
}

/// The tabs of a line as spaces, for which GDI has no character.
fn untabbed(line: &str) -> String {
    let mut column = 0;
    let mut text = String::with_capacity(line.len());
    for character in line.chars() {
        let count = if character == '\t' { 8 - column % 8 } else { 1 };
        text.extend(iter::repeat_n(if character == '\t' { ' ' } else { character }, count));
        column += count;
    }
    text
}

/// How many units of `text` fit into so many dots, and how wide all of it is.
fn fitting(printer: &Printer, text: &[u16], width: i32) -> (usize, i32) {
    let text = text.get(..MOST).unwrap_or(text);
    let mut fits = 0;
    let mut size = Extent::default();
    // SAFETY: the text is as long as it says, and both places outlive the call.
    unsafe {
        GetTextExtentExPointW(
            printer.0,
            text.as_ptr(),
            text.len() as i32,
            width,
            &raw mut fits,
            std::ptr::null_mut(),
            &raw mut size,
        )
    };
    (usize::try_from(fits).unwrap_or_default(), size.cx)
}

/// The lines on the paper. As in a terminal, a line breaks wherever it is full.
fn rows(printer: &Printer, text: &str, width: i32) -> Vec<Vec<u16>> {
    let mut rows = Vec::new();
    for line in lines(text) {
        let units: Vec<u16> = untabbed(line).encode_utf16().collect();
        let mut left = units.as_slice();
        loop {
            let mut end = fitting(printer, left, width).0.clamp(1, left.len().max(1));
            // Both halves of a character stay together, and one shows however narrow the paper is.
            if left.get(end).is_some_and(|unit| (0xDC00..0xE000).contains(unit)) {
                end = if end > 1 { end - 1 } else { 2 };
            }
            let (row, rest) = left.split_at_checked(end).unwrap_or((left, &[]));
            rows.push(row.to_vec());
            if rest.is_empty() {
                break;
            }
            left = rest;
        }
    }
    rows
}

/// Prints `text`. `begun` runs as soon as no dialog is open any more: a printer that writes files
/// asks for the name of one first.
pub fn print(printer: &Printer, text: &str, begun: impl FnOnce()) -> Result<(), String> {
    let name = wide("Kudari");
    let document = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: name.as_ptr(),
        ..Default::default()
    };
    // SAFETY: the name ends with a zero, and it and the document outlive the call.
    let started = unsafe { StartDocW(printer.0, &raw const document) } > 0;
    let error = std::io::Error::last_os_error();
    begun();
    if !started {
        // The user gave up at the name of the file.
        let given_up = error.raw_os_error() == Some(1223);
        return if given_up { Ok(()) } else { Err(error.to_string()) };
    }
    if pages(printer, text) {
        // SAFETY: the document began.
        unsafe { EndDoc(printer.0) };
        Ok(())
    } else {
        let error = std::io::Error::last_os_error();
        // SAFETY: the document began.
        unsafe { AbortDoc(printer.0) };
        Err(error.to_string())
    }
}

/// Writes all pages. False if the printer took one of them no more.
fn pages(printer: &Printer, text: &str) -> bool {
    let sheet = Sheet::new(printer);
    let font = font(&sheet);
    let write = |units: &[u16], (x, y): (f32, f32)| {
        let x = (x * sheet.dots.0) as i32 - sheet.corner.0;
        let y = (y * sheet.dots.1) as i32 - sheet.corner.1;
        // SAFETY: the text is as long as it says.
        unsafe { TextOutW(printer.0, x, y, units.as_ptr(), units.len() as i32) };
    };
    // SAFETY: the font lives until its place has the one from before again.
    let before = unsafe { SelectObject(printer.0, font.0) };
    let rows = rows(printer, text, sheet.width());
    let done = rows.chunks(sheet.page.lines).enumerate().all(|(index, rows)| {
        // SAFETY: the document began. A page may take the settings of the text back.
        let begun = unsafe { StartPage(printer.0) > 0 };
        // SAFETY: the font is that from above.
        unsafe {
            SelectObject(printer.0, font.0);
            SetTextAlign(printer.0, TA_BASELINE);
        }
        for (line, row) in rows.iter().enumerate() {
            write(row, (sheet.page.left, sheet.page.baseline(line)));
        }
        let number: Vec<u16> = (index + 1).to_string().encode_utf16().collect();
        let width = fitting(printer, &number, i32::MAX).1 as f32 / sheet.dots.0;
        write(&number, sheet.page.number(width));
        // SAFETY: the page began.
        begun && unsafe { EndPage(printer.0) > 0 }
    });
    // SAFETY: what was selected before is still there.
    unsafe { SelectObject(printer.0, before) };
    done
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Graphics::Gdi::CreateCompatibleDC;

    use super::*;

    #[test]
    fn a_long_line_goes_on_below() {
        // SAFETY: takes nothing. It measures as the screen does.
        let printer = Printer(unsafe { CreateCompatibleDC(std::ptr::null_mut()) });
        let sheet = Sheet::new(&printer);
        let font = font(&sheet);
        // SAFETY: the font outlives what is drawn with it.
        unsafe { SelectObject(printer.0, font.0) };
        let ten = fitting(&printer, &[u16::from(b'a'); 10], i32::MAX).1;
        let texts = |text: &str, width: i32| -> Vec<String> {
            let rows = rows(&printer, text, width);
            rows.iter().map(|row| String::from_utf16(row).unwrap()).collect()
        };
        assert_eq!(texts("abcdefghijklm\n\nx\n\n", ten), ["abcdefghij", "klm", "", "x"]);
        assert_eq!(texts("ab", 0), ["a", "b"], "it ends, however small the paper is");
        assert_eq!(texts("\u{1f600}\u{1f600}", 0), ["\u{1f600}", "\u{1f600}"]);
        assert_eq!(texts("", ten), [""]);
        let long = "a".repeat(3 * MOST);
        assert_eq!(texts(&long, i32::MAX).concat(), long);
    }

    #[test]
    fn tabs_reach_the_next_eighth_column() {
        assert_eq!(untabbed("ab\tc\t\td"), "ab      c               d");
    }
}
