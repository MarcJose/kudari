// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Questions to the desktop portal, whose answers come as a signal once the user is done.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy};

use crate::Program;

const SERVICE: &str = "org.freedesktop.portal.Desktop";

/// What the portal tells with an answer.
pub type Results = HashMap<String, OwnedVariant>;

pub async fn connect(program: &Program) -> zbus::Result<Connection> {
    // The portal may have to start.
    program.bus().method_timeout(Duration::from_secs(30)).build().await
}

/// Asks with `call`, which gets the token for the question, and waits for the user as long as it
/// takes. Nothing if they closed the dialog.
pub async fn ask(
    connection: &Connection,
    call: impl AsyncFnOnce(String) -> zbus::Result<OwnedObjectPath>,
) -> zbus::Result<Option<Results>> {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let token = format!("kudari_{}", ASKED.fetch_add(1, Ordering::Relaxed));
    let sender = connection
        .unique_name()
        .map(|name| name.replace(':', "").replace('.', "_"));
    let handle = format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        sender.unwrap_or_default()
    );
    // Before the question: the answer may come at once.
    let request = Proxy::new(connection, SERVICE, handle, "org.freedesktop.portal.Request").await?;
    let mut answers = request.receive_signal("Response").await?;
    call(token).await?;
    let Some(answer) = answers.next().await else {
        return Err(zbus::Error::Failure("the portal is gone".to_owned()));
    };
    let (code, results): (u32, Results) = answer.body().deserialize()?;
    match code {
        0 => Ok(Some(results)),
        1 => Ok(None),
        _ => Err(zbus::Error::Failure("the dialog ended by itself".to_owned())),
    }
}
