// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The dialog of the desktop that asks for a file, by the portal for it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use zbus::{OwnedObjectPath, Variant, proxy};

use crate::Program;
use crate::portal;
use crate::queue::Queue;

#[proxy(
    interface = "org.freedesktop.portal.FileChooser",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait FileChooser {
    fn save_file(
        &self,
        parent: &str,
        title: &str,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

/// The file of an address such as `file:///home/ada/a%20b`.
fn path(address: &str) -> Option<PathBuf> {
    let text = address.strip_prefix("file://")?;
    let mut bytes = text.get(text.find('/')?..)?.bytes();
    let mut path = Vec::new();
    while let Some(byte) = bytes.next() {
        path.push(if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    Some(OsString::from_vec(path).into())
}

/// A question for a file that does not exist yet, or may be overwritten.
pub struct Order {
    /// What the dialog says it is for.
    pub title: String,
    /// The name that it begins with.
    pub name: String,
    /// Where the dialog begins.
    pub folder: Option<PathBuf>,
    pub done: Box<dyn FnOnce(Option<PathBuf>) + Send>,
}

/// The file that the user chose, or nothing if they did not.
async fn ask(program: &Program, order: &Order) -> zbus::Result<Option<PathBuf>> {
    let connection = portal::connect(program).await?;
    let chooser = FileChooserProxy::new(&connection).await?;
    let results = portal::ask(&connection, async |token| {
        let mut options = HashMap::from([
            ("handle_token", Variant::from(token)),
            ("current_name", Variant::from(order.name.as_str())),
            ("modal", Variant::from(false)),
        ]);
        if let Some(folder) = &order.folder {
            let mut bytes = folder.as_os_str().as_bytes().to_vec();
            bytes.push(0);
            options.insert("current_folder", Variant::from(bytes));
        }
        chooser.save_file("", &order.title, options).await
    });
    let files = results.await?.and_then(|mut results| results.remove("uris"));
    let files = files.map(Vec::<String>::try_from).transpose()?;
    Ok(files.unwrap_or_default().first().and_then(|address| path(address)))
}

/// Asks one question after the other.
pub async fn run(program: &Program, orders: &Queue<Order>) {
    loop {
        let order = orders.next().await;
        let file = ask(program, &order).await.unwrap_or_else(|error| {
            eprintln!("kudari: the desktop has no dialog for files: {error}");
            None
        });
        (order.done)(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_paths() {
        let path = |address: &str| super::path(address).map(|path| path.into_os_string().into_vec());
        assert_eq!(path("file:///home/a%20b").as_deref(), Some(&b"/home/a b"[..]));
        assert_eq!(path("file://here/%c3%A4%ff").as_deref(), Some(&b"/\xc3\xa4\xff"[..]));
        for odd in ["http:///a", "file:", "file://a", "file:///%2", "file:///%zz", "/a"] {
            assert_eq!(path(odd), None, "{odd}");
        }
    }
}
