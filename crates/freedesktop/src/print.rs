// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The dialog of the desktop for printing, by the portal for it.

use std::collections::HashMap;
use std::fs::{File, OpenOptions, remove_file};
use std::io::{self, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use zbus::{Fd, OwnedObjectPath, OwnedVariant, Variant, proxy};

use crate::Program;
use crate::portal::{self, Results};
use crate::queue::Queue;
use crate::reply::Reply;

#[proxy(
    interface = "org.freedesktop.portal.Print",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait Print {
    fn prepare_print(
        &self,
        parent: &str,
        title: &str,
        settings: HashMap<&str, Variant<'_>>,
        page_setup: HashMap<&str, Variant<'_>>,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;

    fn print(
        &self,
        parent: &str,
        title: &str,
        file: Fd<'_>,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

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

impl Paper {
    fn new(setup: &HashMap<String, OwnedVariant>) -> Self {
        let length = |name: &str| {
            let length = f64::try_from(setup.get(name)?.clone()).ok()?;
            (length.is_finite() && length >= 0.0).then_some(length)
        };
        let usual = Self::default();
        let side = |name: &str, usual: f64| length(name).filter(|side| *side > 0.0).unwrap_or(usual);
        let (width, height) = (side("Width", usual.width), side("Height", usual.height));
        // The sizes are those of the sheet, however it lies.
        let lies = setup.get("Orientation").and_then(|way| <&str>::try_from(&**way).ok());
        let lies = lies.is_some_and(|way| way.contains("landscape"));
        let margins = ["MarginTop", "MarginRight", "MarginBottom", "MarginLeft"];
        Self {
            width: if lies { height } else { width },
            height: if lies { width } else { height },
            margins: margins.map(|name| length(name).unwrap_or(0.0)),
        }
    }
}

/// Something to print.
pub struct Order {
    /// What the dialog says it is for, and the list of the printer.
    pub title: String,
    /// Draws the pages as a PDF.
    pub draw: Box<dyn FnOnce(Paper) -> Option<Vec<u8>> + Send>,
    /// The dialog is gone.
    pub done: Box<dyn FnOnce() + Send>,
}

/// A file without a name, which only the portal gets: the output of a terminal is for nobody else.
fn file(bytes: &[u8]) -> io::Result<File> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let path = folder.join(format!("kudari-print-{}", std::process::id()));
    let options = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path);
    let mut file = options?;
    remove_file(&path)?;
    file.write_all(bytes)?;
    file.rewind()?;
    Ok(file)
}

async fn print(program: &Program, order: Order) -> zbus::Result<()> {
    let Order { title, draw, done } = order;
    let connection = portal::connect(program).await;
    let chosen = async {
        let connection = connection?;
        let portal = PrintProxy::new(&connection).await?;
        let chosen = portal::ask(&connection, async |token| {
            let options = HashMap::from([("handle_token", Variant::from(token)), ("modal", Variant::from(false))]);
            let nothing = HashMap::new;
            portal.prepare_print("", &title, nothing(), nothing(), options).await
        });
        zbus::Result::Ok((chosen.await?, connection))
    };
    let chosen = chosen.await;
    done();
    let (Some(mut chosen), connection) = chosen? else {
        return Ok(());
    };
    let token = chosen.remove("token").map(u32::try_from).transpose()?;
    let setup = chosen.remove("page-setup").map(Results::try_from).transpose()?;
    let paper = Paper::new(&setup.unwrap_or_default());
    // Many pages take a while, and the tray must not wait for them.
    let pages = Reply::default();
    let drawn = pages.clone();
    let drawing = std::thread::Builder::new().name("kudari-print".to_owned());
    drawing.spawn(move || drawn.fill(draw(paper)))?;
    let Some(pages) = pages.await else {
        return Err(zbus::Error::Failure("the pages could not be drawn".to_owned()));
    };
    let file = file(&pages)?;
    let portal = PrintProxy::new(&connection).await?;
    let sent = portal::ask(&connection, async |handle| {
        let mut options = HashMap::from([("handle_token", Variant::from(handle))]);
        // The choice of before, so that it does not ask again.
        options.extend(token.map(|token| ("token", Variant::from(token))));
        portal.print("", &title, Fd::from(&file), options).await
    });
    sent.await.map(|_| ())
}

/// Prints one after the other.
pub async fn run(program: &Program, orders: &Queue<Order>) {
    loop {
        if let Err(error) = print(program, orders.next().await).await {
            eprintln!("kudari: the desktop could not print: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(setup: &[(&str, Variant<'_>)]) -> Paper {
        let setup = setup.iter().map(|(name, value)| {
            let value = OwnedVariant::try_from(value.clone()).unwrap();
            ((*name).to_owned(), value)
        });
        Paper::new(&setup.collect())
    }

    #[test]
    fn the_paper_is_that_of_the_dialog() {
        assert_eq!(paper(&[]), Paper::default());
        let letter = [
            ("Width", Variant::from(215.9)),
            ("Height", Variant::from(279.4)),
            ("MarginTop", Variant::from(5.0)),
            ("MarginLeft", Variant::from(7.0)),
        ];
        let chosen = paper(&letter);
        assert_eq!((chosen.width, chosen.height), (215.9, 279.4));
        assert_eq!(chosen.margins, [5.0, 0.0, 0.0, 7.0]);
        let lies = paper(&[("Orientation", Variant::from("landscape"))]);
        assert_eq!((lies.width, lies.height), (297.0, 210.0));
        for odd in [-1.0, f64::NAN, f64::INFINITY] {
            let names = ["Width", "Height", "MarginTop", "MarginLeft"];
            let odd = names.map(|name| (name, Variant::from(odd)));
            assert_eq!(paper(&odd), Paper::default());
        }
    }
}
