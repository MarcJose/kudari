// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Prints the output of a terminal, with the dialog of GNOME.

use std::error::Error;

use cairo::{Context, PdfSurface, PdfVersion};
use gtk::prelude::*;
use gtk::{Unit, gio, glib, pango};
use kudari_core::paper::{Page, Paper, SIZE, lines};
use pangocairo::functions::{create_layout, show_layout_line};

/// Asks for a printer and prints `text` in the font `family`. `then` runs once the dialog is gone.
pub async fn ask(window: gtk::Window, title: String, text: String, family: String, then: impl FnOnce()) {
    let dialog = gtk::PrintDialog::builder().title(title).modal(true).build();
    let setup = dialog.setup_future(Some(&window)).await;
    then();
    let done = async {
        let setup = setup?;
        let paper = paper(&setup.page_setup());
        // Many pages take a while, and the terminals must not wait for them.
        let pages = gio::spawn_blocking(move || pages(&text, &family, &paper)).await;
        let failed = |error: &str| glib::Error::new(gio::IOErrorEnum::Failed, error);
        let pages = pages.map_err(|_| failed("the pages could not be drawn"))?;
        let pages = pages.map_err(|error| failed(&error.to_string()))?;
        let printer = dialog.print_future(None::<&gtk::Window>, Some(&setup)).await?;
        let written = printer.write_all_future(pages, glib::Priority::DEFAULT).await;
        written.map_err(|(_, error)| error)?;
        printer.close_future(glib::Priority::DEFAULT).await
    };
    match done.await {
        Err(error) if !error.matches(gtk::DialogError::Dismissed) => {
            eprintln!("kudari: the output could not be printed: {error}");
        }
        _ => {}
    }
}

/// The sheet as it lies, in the sizes that the user chose.
fn paper(setup: &gtk::PageSetup) -> Paper {
    let unit = Unit::Mm;
    Paper {
        width: setup.paper_width(unit),
        height: setup.paper_height(unit),
        margins: [
            setup.top_margin(unit),
            setup.right_margin(unit),
            setup.bottom_margin(unit),
            setup.left_margin(unit),
        ],
    }
}

/// A line on the paper. Its layout has to stay as long as it is needed.
type Row = (pango::Layout, pango::LayoutLine);

/// Lays out one line of the terminal, which takes as many on the paper as it needs.
fn rows(context: &Context, font: &pango::FontDescription, text: &str, page: &Page) -> Vec<Row> {
    let layout = create_layout(context);
    layout.set_font_description(Some(font));
    // As in a terminal, a line breaks wherever it is full.
    layout.set_wrap(pango::WrapMode::Char);
    layout.set_width((page.inner * pango::SCALE as f32) as i32);
    let whole = pango::AttrList::new();
    whole.insert(pango::AttrInt::new_insert_hyphens(false));
    layout.set_attributes(Some(&whole));
    layout.set_text(text);
    let lines = layout.lines_readonly().into_iter();
    lines.map(|line| (layout.clone(), line)).collect()
}

/// The pages with `text` as a PDF.
fn pages(text: &str, family: &str, paper: &Paper) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
    let page = paper.page();
    let surface = PdfSurface::for_stream(page.width.into(), page.height.into(), Vec::new())?;
    // One that every program for printing reads.
    surface.restrict(PdfVersion::_1_4)?;
    let context = Context::new(&surface)?;
    let mut font = pango::FontDescription::new();
    font.set_family(family);
    font.set_absolute_size(f64::from(SIZE) * f64::from(pango::SCALE));
    let show = |(_, line): &Row, (x, y): (f32, f32)| {
        context.move_to(x.into(), y.into());
        show_layout_line(&context, line);
    };
    let mut left = lines(text)
        .flat_map(|line| rows(&context, &font, line, &page))
        .peekable();
    let mut number = 0;
    while left.peek().is_some() {
        number += 1;
        for (index, line) in left.by_ref().take(page.lines).enumerate() {
            show(&line, (page.left, page.baseline(index)));
        }
        for line in rows(&context, &font, &number.to_string(), &page) {
            let width = line.1.extents().1.width() as f32 / pango::SCALE as f32;
            show(&line, page.number(width));
        }
        context.show_page()?;
    }
    drop(left);
    let stream = surface.finish_output_stream().map_err(|error| error.error)?;
    let pages = stream.downcast::<Vec<u8>>();
    Ok(*pages.map_err(|_| cairo::Error::WriteError)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "monospace";

    /// How many pages there are.
    fn count(text: &str, paper: &Paper) -> usize {
        let pdf = pages(text, FAMILY, paper).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        let pdf = String::from_utf8_lossy(&pdf);
        let count = pdf.split("/Count ").nth(1).unwrap();
        let end = count.find(|digit: char| !digit.is_ascii_digit()).unwrap();
        count[..end].parse().unwrap()
    }

    #[test]
    fn long_outputs_go_on_at_the_next_page() {
        let paper = Paper::default();
        let fits = paper.page().lines;
        assert_eq!(count("", &paper), 1);
        assert_eq!(
            count(&"line\n".repeat(fits), &paper),
            1,
            "nor one more for the last end"
        );
        assert_eq!(count(&"line\n".repeat(fits + 1), &paper), 2);
        let tiny = Paper {
            width: 1.0,
            height: 1.0,
            margins: [9.0; 4],
        };
        assert_eq!(count("ab", &tiny), 2, "it ends, however small the paper is");
    }

    #[test]
    fn a_full_line_goes_on_in_the_next_one() {
        let page = Paper::default().page();
        let surface = PdfSurface::for_stream(100.0, 100.0, Vec::new()).unwrap();
        let context = Context::new(&surface).unwrap();
        let mut font = pango::FontDescription::from_string(FAMILY);
        font.set_absolute_size(f64::from(SIZE) * f64::from(pango::SCALE));
        let text = "ab ".repeat(100);
        let broken = rows(&context, &font, &text, &page);
        assert!(broken.len() > 1);
        assert_eq!(
            broken.iter().map(|(_, line)| line.length()).sum::<i32>(),
            300,
            "nothing is lost"
        );
        let widths = broken.iter().map(|(_, line)| line.extents().0.width() / pango::SCALE);
        assert!(widths.into_iter().all(|width| width > 0 && width as f32 <= page.inner));
        assert_eq!(rows(&context, &font, "", &page).len(), 1, "an empty line stays");
    }
}
