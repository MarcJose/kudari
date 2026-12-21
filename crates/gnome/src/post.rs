// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Brings what other threads report to that of the window.

use std::sync::OnceLock;

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use kudari_core::pane::HintFiles;
use kudari_core::runner::Event;
use kudari_core::services::Selection;
use kudari_core::sessions::TerminalId;

pub enum Mail {
    /// Something from the thread of a terminal.
    Terminal(Event),
    /// Files for the numbers of the links, which a look on another thread found.
    HintFiles(TerminalId, HintFiles),
    /// A text for the clipboard, with its colors as HTML where it has them.
    Copy(Selection, String, Option<String>),
    /// What was copied or selected, for the terminal that asked.
    Paste(TerminalId, String),
    /// The extension came or went, or the screens are others now.
    Shell,
}

static BOX: OnceLock<UnboundedSender<Mail>> = OnceLock::new();

/// Gives what [`send`] brings from now on. Once for the process.
pub fn open() -> UnboundedReceiver<Mail> {
    let (sender, receiver) = unbounded();
    let _ = BOX.set(sender);
    receiver
}

/// Sends a mail from any thread.
pub fn send(mail: Mail) {
    if let Some(sender) = BOX.get() {
        // Fails only once the window is gone, which nobody needs it for then.
        let _ = sender.unbounded_send(mail);
    }
}
