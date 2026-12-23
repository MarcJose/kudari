// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Brings what other threads report, and what is due later, to the main thread, where the window is.

use std::cell::OnceCell;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use kudari_core::agent::{Caller, Request};
use kudari_core::callers::Answer;
use kudari_core::dialogs::Dialog;
use kudari_core::handoff::Promise;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Event;
use kudari_core::scripted::Call;
use kudari_core::services::Selection;
use kudari_core::sessions::{SessionId, TerminalId};
use serde_json::Value;

use crate::bar::Act;
use crate::carry::Load;
use crate::grip::Hold;
use crate::search::Wish;
use crate::settings;

pub enum Mail {
    /// Something from the thread of a terminal.
    Terminal(Event),
    /// Files for the numbers of the links, which a look on another thread found.
    HintFiles(TerminalId, HintFiles),
    /// A text for the clipboard, with its colors as HTML where it has them.
    Copy(Selection, String, Option<String>),
    /// A moment came that the window waited for: the one of `number` of what it waits for.
    Due(Wait, u64),
    /// The view had an event or drew a frame: the app may have something to do after that.
    React,
    /// macOS has other colors now.
    Look,
    /// The key from anywhere was pressed.
    Toggle,
    /// The icon in the menu bar was clicked.
    Tray,
    /// It was clicked for its menu.
    TrayMenu,
    /// `VoiceOver` may have come or gone.
    Listens,
    /// The user did something in the bar.
    Bar(Act),
    /// And in the search bar.
    Search(Wish),
    /// And in the settings.
    Settings(settings::Wish),
    /// The menu of a terminal opens at this place of the view.
    TerminalMenu(f64, f64),
    /// Something was dropped there.
    Dropped(f64, f64, Load),
    /// The user drags the lower edge of the window.
    Edge(Hold),
    /// They want another try with the shell that did not start.
    Again,
    /// The user picked an entry of a menu, in the one of a tab for that tab.
    Pick(Value, Option<SessionId>),
    /// The user chose a file for the output of a terminal, or none: for what is there, or from now on.
    File(TerminalId, bool, Option<PathBuf>),
    /// The dialog for a printer is gone.
    Printed,
    /// A notification was clicked.
    Open,
    /// The user answered the dialog of this number: with what they put in, or nothing where they did
    /// not accept.
    Answer(u64, Option<Dialog>),
    /// An AI agent asks for something.
    Agent(String, Request, Promise<Answer>),
    /// A script does.
    Script(Call),
    /// The agent went.
    Left(String),
    /// It wants access, and this is its program.
    Asks(String, Caller),
}

/// What the window waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The next look at the programs in the terminals.
    Look,
    /// The settings no longer mark what the search found.
    Mark,
    /// The terminals change by themselves, as a cursor that blinks.
    Tick,
}

/// What came and is not read yet.
static WAITING: Mutex<Vec<Mail>> = Mutex::new(Vec::new());

thread_local! {
    /// Who reads it, on the main thread.
    static READER: OnceCell<Box<dyn Fn(Vec<Mail>)>> = const { OnceCell::new() };
}

/// Gives what [`send`] brings to `reader` from now on, on the main thread. Once for the process.
pub fn open(reader: impl Fn(Vec<Mail>) + 'static) {
    READER.with(|cell| {
        let _ = cell.set(Box::new(reader));
    });
}

/// Sends a mail from any thread. Those that come together are read together.
pub fn send(mail: Mail) {
    let first = {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.push(mail);
        waiting.len() == 1
    };
    if first {
        DispatchQueue::main().exec_async(deliver);
    }
}

/// Whether something came that is not read yet.
#[cfg(test)]
pub fn waits() -> bool {
    !WAITING.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
}

/// Sends `Due(wait, number)` after `time`.
pub fn later(time: Duration, wait: Wait, number: u64) {
    let when = DispatchTime::try_from(time).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, move || send(Mail::Due(wait, number)));
}

/// Reads what came, on the main thread.
fn deliver() {
    let mails = std::mem::take(&mut *WAITING.lock().unwrap_or_else(PoisonError::into_inner));
    READER.with(|reader| {
        if let Some(reader) = reader.get() {
            reader(mails);
        }
    });
}
