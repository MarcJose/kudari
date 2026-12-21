// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Brings what other threads report to that of the window.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use accesskit::ActionRequest;
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use cosmic::iced::{Subscription, window};
use kudari_core::agent::Request;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Event;
use kudari_core::sessions::TerminalId;
use kudari_freedesktop::agents::{Answer, Caller};
use kudari_freedesktop::reply::Promise;
use kudari_freedesktop::scripts::Call;

/// What of a terminal goes to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub terminal: TerminalId,
    /// All from now on, instead of what is there.
    pub onwards: bool,
}

pub enum Mail {
    /// Something from the thread of a terminal.
    Terminal(Event),
    /// Files for the numbers of the links, which a look on another thread found.
    HintFiles(TerminalId, HintFiles),
    /// The tray, from the thread that talks to the desktop.
    Desktop(kudari_freedesktop::Event),
    /// The file that the user chose for the output of a terminal, if they did.
    File(Output, Option<PathBuf>),
    /// The dialog for printing is gone.
    Printed,
    /// An AI agent wants something.
    Agent(Option<String>, Request, Promise<Answer>),
    /// The program of an agent that the user has to be asked about.
    Asks(String, Caller),
    /// An agent went.
    Left(String),
    /// A script wants something.
    Script(Call),
    /// The graphics card has nothing of the frames any more.
    Lost,
    /// A screen reader came or went.
    Reader,
    /// It asks something of a window.
    Reads(window::Id, ActionRequest),
}

struct Letterbox {
    mails: Vec<Mail>,
    /// Tells the window that mail came, once it listens.
    bell: Option<UnboundedSender<()>>,
}

static LETTERBOX: Mutex<Letterbox> = Mutex::new(Letterbox {
    mails: Vec::new(),
    bell: None,
});

fn open() -> MutexGuard<'static, Letterbox> {
    LETTERBOX.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Letterbox {
    fn ring(&self) {
        if let Some(bell) = &self.bell {
            let _ = bell.unbounded_send(());
        }
    }
}

/// Sends a mail from any thread. The bell rings only for the first one that waits.
pub fn send(mail: Mail) {
    let mut post = open();
    post.mails.push(mail);
    if post.mails.len() == 1 {
        post.ring();
    }
}

/// What came until now, in its order.
pub fn take() -> Vec<Mail> {
    std::mem::take(&mut open().mails)
}

/// Rings each time that mail waits for [`take`].
pub fn bell() -> Subscription<()> {
    Subscription::run(|| {
        let (sender, receiver) = unbounded();
        let mut post = open();
        post.bell = Some(sender);
        if !post.mails.is_empty() {
            post.ring();
        }
        receiver.map(|()| ())
    })
}
