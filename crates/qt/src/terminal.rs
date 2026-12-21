// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The terminals of the core, heard on the thread of Qt.

pub use kudari_core::terminal::*;

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::frontend::frontend;
use crate::services::Clipboard;
use crate::sessions::TerminalId;

/// Output is reported once a frame; see [`FrameGate`].
static GATE: Mutex<Option<FrameGate>> = Mutex::new(None);

fn gate<R>(work: impl FnOnce(&mut FrameGate) -> R) -> R {
    work(
        GATE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default(),
    )
}

/// The item of `terminal` asked for a frame.
pub fn frame_asked(terminal: TerminalId) {
    gate(|gate| gate.asked(terminal));
}

/// The frame of `terminal` begins; called from the render thread while the thread of Qt waits.
pub fn frame_painted(terminal: TerminalId) {
    gate(|gate| gate.painted(terminal));
}

/// Lets the output of terminals that asked for no frame be reported again, and gives up
/// frames that did not come within `longest`.
pub fn release_held(longest: Duration) {
    gate(|gate| gate.release(longest));
}

/// Hands what the terminals report to the controller, on the thread of Qt.
struct Qt;

impl Listener for Qt {
    fn run(&self, work: Box<dyn FnOnce() + Send>) {
        crate::controller::queue(move |_| work());
    }

    fn report(&self, terminal: TerminalId, report: Report) {
        crate::controller::queue(move |controller| match report {
            Report::Output(pending) => {
                controller.terminal_output(terminal);
                gate(|gate| gate.hold(terminal, pending));
            }
            Report::Bell(pending) => {
                drop(pending);
                controller.terminal_bell(terminal);
            }
            Report::Exited => controller.terminal_exited(terminal),
            Report::Failed => controller.terminal_failed(terminal),
            Report::Copied(copied) => controller.terminal_copied(terminal, copied),
            Report::Missed(text) => {
                let _ = frontend().notify("filesMissed", &text);
            }
        });
    }

    fn clipboard(&self) -> &dyn Clipboard {
        frontend()
    }
}

/// Lets the terminals report to the controller.
pub fn listen() {
    set_listener(&Qt);
}

/// Opens a link, with `:line:column` after a file going to the configured editor.
pub fn open_link(link: &str) {
    kudari_core::terminal::open_link(link, frontend());
}
