// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Prints the output of a terminal, with the dialog of macOS. The pages are a view, which macOS draws
//! page by page, for the preview as well.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use kudari_core::paper::{Page, Paper, SIZE, lines};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSGraphicsContext, NSPrintInfo, NSPrintOperation, NSPrintPanelOptions, NSResponder, NSView, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSCopying, NSInteger, NSPoint, NSRange, NSRect, NSSize, NSString};

use crate::fonts::{self, Font};

/// A point in millimeters.
const POINT: f64 = 25.4 / 72.0;

/// The sheet as it lies, in the sizes that the user chose.
fn paper(info: &NSPrintInfo) -> Paper {
    let NSSize { width, height } = info.paperSize();
    // The part that the printer reaches, counted from below.
    let NSRect { origin, size } = info.imageablePageBounds();
    let margins = [
        height - origin.y - size.height,
        width - origin.x - size.width,
        origin.y,
        origin.x,
    ];
    Paper {
        width: width * POINT,
        height: height * POINT,
        margins: margins.map(|margin| margin.max(0.0) * POINT),
    }
}

/// The lines on the paper, as parts of `text`. As in a terminal, a line breaks wherever it is full.
fn rows(text: &str, font: &Font, width: f64) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    for line in lines(text) {
        // Where the line is in the whole text.
        let mut from = line.as_ptr().addr() - text.as_ptr().addr();
        for length in fonts::broken(font, line, width) {
            rows.push(from..from + length);
            from += length;
        }
    }
    rows
}

pub struct Ivars {
    text: String,
    font: Font,
    page: Cell<Option<Page>>,
    rows: RefCell<Vec<Range<usize>>>,
}

define_class!(
    /// All pages below each other.
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Pages;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Pages {}

    impl Pages {
        /// macOS asks anew once the user chose another paper.
        #[unsafe(method(knowsPageRange:))]
        fn knows_page_range(&self, range: *mut NSRange) -> bool {
            let operation = NSPrintOperation::currentOperation(self.mtm());
            if let Some(operation) = &operation {
                let count = self.lay_out(&operation.printInfo());
                // SAFETY: macOS gives room for a range.
                unsafe { range.write(NSRange::new(1, count)) };
            }
            operation.is_some()
        }

        #[unsafe(method(rectForPage:))]
        fn rect_for_page(&self, number: NSInteger) -> NSRect {
            self.area(usize::try_from(number - 1).unwrap_or_default())
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            let Some(context) = NSGraphicsContext::currentContext() else {
                return;
            };
            let context = context.CGContext();
            let Ivars { text, font, page, rows } = self.ivars();
            let Some(page) = page.get() else {
                return;
            };
            for (number, rows) in rows.borrow().chunks(page.lines).enumerate() {
                let NSRect { origin, size } = self.area(number);
                let top = origin.y + size.height;
                if top <= dirty.origin.y || origin.y >= dirty.origin.y + dirty.size.height {
                    continue;
                }
                for (index, row) in rows.iter().enumerate() {
                    let line = text.get(row.clone()).unwrap_or_default();
                    fonts::write(&context, font, line, page.left.into(), top - f64::from(page.baseline(index)));
                }
                let number = (number + 1).to_string();
                let (width, _) = fonts::size(&font.0, &number);
                let (x, y) = page.number(width as f32);
                fonts::write(&context, font, &number, x.into(), top - f64::from(y));
            }
        }
    }
);

impl Pages {
    pub fn new(text: String, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            text,
            // As on the other desktops, in their font for text with a fixed width.
            font: fonts::fixed(SIZE.into()),
            page: Cell::default(),
            rows: RefCell::default(),
        });
        // SAFETY: the initializer of `NSView`.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Lays the text out for the paper, and returns how many pages it takes.
    fn lay_out(&self, info: &NSPrintInfo) -> usize {
        let ivars = self.ivars();
        let page = paper(info).page();
        if ivars.page.get() != Some(page) {
            ivars.rows.replace(rows(&ivars.text, &ivars.font, page.inner.into()));
            ivars.page.set(Some(page));
        }
        let count = ivars.rows.borrow().len().div_ceil(page.lines);
        self.setFrameSize(NSSize::new(page.width.into(), f64::from(page.height) * count as f64));
        count
    }

    /// Where a page is, counted from 0. The first one is at the top.
    fn area(&self, number: usize) -> NSRect {
        let Some(page) = self.ivars().page.get() else {
            return NSRect::ZERO;
        };
        let height = f64::from(page.height);
        let below = self.frame().size.height - height * (number + 1) as f64;
        NSRect::new(NSPoint::new(0.0, below), NSSize::new(page.width.into(), height))
    }

    /// What prints them. The margins are those of the pages themselves.
    pub fn operation(&self, info: &NSPrintInfo) -> Retained<NSPrintOperation> {
        info.setTopMargin(0.0);
        info.setBottomMargin(0.0);
        info.setLeftMargin(0.0);
        info.setRightMargin(0.0);
        info.setHorizontallyCentered(false);
        info.setVerticallyCentered(false);
        let operation = NSPrintOperation::printOperationWithView_printInfo(self, info);
        operation.setJobTitle(Some(&NSString::from_str("Kudari")));
        operation
    }
}

define_class!(
    /// Hears that the printing ended.
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    pub struct Printing;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Printing {}

    impl Printing {
        #[unsafe(method(printed:success:context:))]
        fn printed(&self, _: &NSPrintOperation, _: bool, _: *mut std::ffi::c_void) {
            (self.ivars())();
        }
    }
);

/// Asks for a printer in a sheet of the window and prints `text`. `then` runs once that is over. What
/// comes back has to stay until then.
pub fn ask(window: &NSWindow, text: String, then: impl Fn() + 'static, mtm: MainThreadMarker) -> Retained<Printing> {
    let this = Printing::alloc(mtm).set_ivars(Box::new(then));
    // SAFETY: the initializer of `NSObject`.
    let printing: Retained<Printing> = unsafe { msg_send![super(this), init] };
    let operation = Pages::new(text, mtm).operation(&NSPrintInfo::sharedPrintInfo().copy());
    let panel = operation.printPanel();
    panel.setOptions(panel.options() | NSPrintPanelOptions::ShowsPaperSize | NSPrintPanelOptions::ShowsOrientation);
    // SAFETY: the method takes what macOS gives it, and the caller keeps its object.
    unsafe {
        operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
            window,
            Some(&printing),
            Some(sel!(printed:success:context:)),
            std::ptr::null_mut(),
        );
    }
    printing
}

/// The pages on the main thread, for `stage.rs`.
#[cfg(test)]
#[allow(dead_code)]
pub mod stage {
    use std::error::Error;
    use std::path::Path;

    use objc2_app_kit::{NSPrintJobSavingURL, NSPrintSaveJob};
    use objc2_core_foundation::CFURL;
    use objc2_core_graphics::CGPDFDocument;
    use objc2_foundation::NSURL;

    use super::*;

    /// Prints to a file as the dialog can, and returns how many pages it has.
    fn print(text: &str, file: &Path, mtm: MainThreadMarker) -> Result<usize, Box<dyn Error>> {
        let info = NSPrintInfo::new();
        info.setPaperSize(NSSize::new(595.0, 842.0));
        let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
        // SAFETY: names that AppKit gives, and the value has the type that belongs to its key.
        unsafe {
            info.setJobDisposition(NSPrintSaveJob);
            let _: () = msg_send![&info.dictionary(), setObject: &*url, forKey: NSPrintJobSavingURL];
        }
        let operation = Pages::new(text.to_owned(), mtm).operation(&info);
        operation.setShowsPrintPanel(false);
        operation.setShowsProgressPanel(false);
        assert!(operation.runOperation(), "it prints");
        let url = CFURL::from_file_path(file).ok_or("no address")?;
        let document = CGPDFDocument::with_url(Some(&url)).ok_or("no pages")?;
        Ok(CGPDFDocument::number_of_pages(Some(&document)))
    }

    pub fn run(mtm: MainThreadMarker) -> Result<(), Box<dyn Error>> {
        let folder = std::env::var_os("KUDARI_PICTURES").map_or_else(std::env::temp_dir, Into::into);
        std::fs::create_dir_all(&folder)?;
        let file = folder.join("print.pdf");
        assert_eq!(print("one line", &file, mtm)?, 1);
        let many: Vec<String> = (1..=100)
            .map(|number| format!("{number} {}", "日本 é 👩‍💻 ab ".repeat(number % 12)))
            .collect();
        assert_eq!(print(&many.join("\n"), &file, mtm)?, 3);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_line_goes_on_in_the_next_one() {
        let font = fonts::fixed(SIZE.into());
        let width = f64::from(Paper::default().page().inner);
        for part in ["ab ", "日本", "e\u{301}", "👩‍💻"] {
            let text = format!("first\n\n{}", part.repeat(200));
            let rows = rows(&text, &font, width);
            assert_eq!(text.get(rows[0].clone()), Some("first"));
            assert!(rows[1].is_empty(), "an empty line stays");
            assert!(rows.len() > 3, "{part}");
            let whole: String = rows[2..].iter().filter_map(|row| text.get(row.clone())).collect();
            assert_eq!(
                whole,
                part.repeat(200).trim_end(),
                "nothing but the blank at the end is lost"
            );
            for row in &rows {
                let line = text.get(row.clone()).unwrap();
                assert!(fonts::size(&font.0, line.trim_end()).0 <= width + 0.01, "{line}");
            }
        }
    }

    #[test]
    fn a_line_breaks_however_small_the_paper_is() {
        let font = fonts::fixed(SIZE.into());
        assert_eq!(rows("ab", &font, 1.0), [0..1, 1..2]);
        assert_eq!(rows("日本", &font, 1.0), [0..3, 3..6]);
    }
}
