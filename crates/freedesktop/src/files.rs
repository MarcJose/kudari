// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The dialog of the desktop that asks for a file, by the portal for it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use futures_util::StreamExt;
use zbus::{OwnedObjectPath, OwnedVariant, Proxy, Variant, proxy};

use crate::Program;
use crate::queue::Queue;

const SERVICE: &str = "org.freedesktop.portal.Desktop";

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

/// The file of an address such as `file:///home/me/a%20b`.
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

type Answer = (u32, HashMap<String, OwnedVariant>);

/// The file that the user chose, or nothing if they did not.
async fn ask(program: &Program, order: &Order, number: u32) -> zbus::Result<Option<PathBuf>> {
    // The portal may have to start, and the dialog waits for the user as long as it takes.
    let bus = program.bus().method_timeout(std::time::Duration::from_secs(30));
    let connection = bus.build().await?;
    let token = format!("kudari_{number}");
    let sender = connection
        .unique_name()
        .map(|name| name.replace(':', "").replace('.', "_"));
    let handle = format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        sender.unwrap_or_default()
    );
    // Before the question: the answer may come at once.
    let request = Proxy::new(&connection, SERVICE, handle, "org.freedesktop.portal.Request").await?;
    let mut answers = request.receive_signal("Response").await?;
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
    let portal = FileChooserProxy::new(&connection).await?;
    portal.save_file("", &order.title, options).await?;
    let Some(answer) = answers.next().await else {
        return Err(zbus::Error::Failure("the portal is gone".to_owned()));
    };
    let (code, mut results): Answer = answer.body().deserialize()?;
    match code {
        0 => {}
        // The user closed the dialog.
        1 => return Ok(None),
        _ => return Err(zbus::Error::Failure("the dialog ended by itself".to_owned())),
    }
    let files = results.remove("uris").map(Vec::<String>::try_from).transpose()?;
    Ok(files.unwrap_or_default().first().and_then(|address| path(address)))
}

/// Asks one question after the other.
pub async fn run(program: &Program, orders: &Queue<Order>) {
    let mut number = 0;
    loop {
        let order = orders.next().await;
        number += 1;
        let file = ask(program, &order, number).await.unwrap_or_else(|error| {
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
