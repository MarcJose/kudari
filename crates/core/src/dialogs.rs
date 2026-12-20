// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The small dialogs of the window, for an interface that shows them in its own controls: one at a
//! time, with what the user typed so far, and what becomes of it once they accept.

use std::collections::VecDeque;

use crate::app::{Confirm, Question};
use crate::i18n::{tr, tr_arg};
use crate::menus;
use crate::runner::{Front, Runner};
use crate::sessions::{SessionId, TerminalId};
use crate::terminal;

/// The most lines that a dialog offers to keep.
pub const MOST_LINES: i32 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    Question(Question),
    /// The title of a tab.
    Rename(SessionId, String),
    /// How many lines a terminal keeps.
    History(TerminalId, i32),
    /// The color of a tab, as `#rrggbb`.
    TabColor(SessionId, String),
    About,
}

impl Dialog {
    /// Asks for the title of a tab, starting with the one it has.
    pub fn rename<F: Front>(runner: &mut Runner<F>, session: SessionId) -> Self {
        let tab = runner.model().tabs.into_iter().find(|tab| tab.id == session);
        Self::Rename(session, tab.map_or_default(|tab| tab.title))
    }

    /// Asks how many lines a terminal keeps, starting with those it keeps now.
    #[must_use]
    pub fn history(terminal: TerminalId) -> Self {
        let lines = terminal::backend(terminal).map_or(0, |backend| backend.history_lines());
        Self::History(terminal, i32::try_from(lines).unwrap_or(MOST_LINES).min(MOST_LINES))
    }

    #[must_use]
    pub fn title(&self) -> String {
        // The text of an action as a title, without the dots that promise a dialog.
        let plain = |text: String| {
            let text = text.trim_end_matches("...").trim_end_matches('\u{2026}');
            text.trim_end().to_owned()
        };
        match self {
            Self::Question(question) => question.title.clone(),
            Self::Rename(..) => plain(menus::action_text("rename-session").unwrap_or_default()),
            Self::History(..) => tr("@title:window", "Adjust Scrollback"),
            Self::TabColor(..) => plain(tr("@action", "Tab Color...")),
            Self::About => "Kudari".to_owned(),
        }
    }

    /// What it says, or what it asks for, in paragraphs.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Question(question) => question.plain_text(),
            Self::Rename(..) | Self::TabColor(..) => String::new(),
            Self::History(..) => tr("@label:spinbox", "Lines kept in this terminal:"),
            Self::About => format!(
                "\u{a9} 2026 Marc Jose \u{b7} MIT\n{}\n\n{}: {}\n{}: {}",
                tr("@info:credit", "Kudari started as a rewrite of Yakuake in Rust."),
                tr("@info:credit", "Eike Hein and the Yakuake developers"),
                tr("@info:credit", "Yakuake, the drop-down terminal Kudari grew out of"),
                tr("@info:credit", "The Konsole developers"),
                tr("@info:credit", "Ideas for many terminal options"),
            ),
        }
    }

    /// What the lines take, below their number.
    #[must_use]
    pub fn memory(terminal: TerminalId, lines: i32) -> String {
        let columns = terminal::backend(terminal).map_or(80, |backend| backend.size().0);
        let bytes = terminal::history_bytes(usize::try_from(lines).unwrap_or(0), columns);
        tr_arg("@label", "About %1 of memory.", &size_text(bytes))
    }

    /// The button that accepts, and whether something ends with it. Nothing to accept for a
    /// dialog that only tells.
    #[must_use]
    pub fn accept(&self) -> Option<(String, bool)> {
        Some(match self {
            Self::Question(question) => match question.confirm {
                Confirm::Quit => (tr("@action:button", "Quit"), true),
                Confirm::Close => (tr("@action:button", "Close"), true),
                Confirm::Continue => (tr("@action:button", "Continue"), false),
            },
            Self::Rename(..) | Self::History(..) | Self::TabColor(..) => (tr("@action:button", "OK"), false),
            Self::About => return None,
        })
    }

    /// The button that leaves all as it is.
    #[must_use]
    pub fn cancel(&self) -> String {
        match self {
            Self::About => tr("@action:button", "Close"),
            _ => tr("@action:button", "Cancel"),
        }
    }

    /// Does what the user accepted, or tells that they did not.
    fn done<F: Front>(self, runner: &mut Runner<F>, accepted: bool) {
        match self {
            Self::Question(question) => runner.update(|app| app.answer(question.id, accepted)),
            Self::Rename(session, title) if accepted => runner.update(|app| app.rename_tab(session, &title)),
            Self::History(terminal, lines) if accepted => {
                if let Some(backend) = terminal::backend(terminal) {
                    backend.set_history_lines(usize::try_from(lines).unwrap_or(0));
                }
            }
            Self::TabColor(session, color) if accepted => {
                runner.update(|app| app.set_tab_color(session, Some(color)));
            }
            _ => {}
        }
    }
}

/// A size of memory in the units that the desktops show: Windows calls 1024 bytes a KB.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    let units = if cfg!(windows) {
        ["B", "KB", "MB", "GB"]
    } else {
        ["B", "KiB", "MiB", "GiB"]
    };
    let step = (0..3).find(|step| bytes >> (10 * (step + 1)) == 0).unwrap_or(3);
    let size = bytes as f64 / f64::from(1 << (10 * step));
    let digits = usize::from(step > 0 && size < 10.0);
    format!("{size:.digits$} {}", units.get(step).copied().unwrap_or_default())
}

/// The dialogs that wait, the one that shows first. While there is one, the window stays open
/// though it has no focus.
#[derive(Debug, Default)]
pub struct Dialogs(VecDeque<Dialog>);

impl Dialogs {
    pub fn open<F: Front>(&mut self, runner: &mut Runner<F>, dialog: Dialog) {
        runner.set_dialog(true);
        self.0.push_back(dialog);
    }

    /// The one to show.
    #[must_use]
    pub fn front(&self) -> Option<&Dialog> {
        self.0.front()
    }

    /// The one that shows, to take what the user typed.
    pub fn front_mut(&mut self) -> Option<&mut Dialog> {
        self.0.front_mut()
    }

    /// Takes the answer to the one that shows; the next one follows.
    pub fn answer<F: Front>(&mut self, runner: &mut Runner<F>, accepted: bool) {
        if let Some(dialog) = self.0.pop_front() {
            dialog.done(runner, accepted);
            runner.set_dialog(!self.0.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_have_the_unit_that_suits_them() {
        let texts = [0, 1023, 1536, 20 << 20, 3 << 30, 5 << 40].map(size_text);
        let texts = texts.map(|text| text.replace("iB", "B"));
        assert_eq!(texts, ["0 B", "1023 B", "1.5 KB", "20 MB", "3.0 GB", "5120 GB"]);
    }
}
