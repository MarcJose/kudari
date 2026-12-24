// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The small dialogs of the window, for an interface that shows them in its own controls: one at a
//! time, with what the user typed so far, and what becomes of it once they accept.

use std::collections::VecDeque;

use crate::agent::Asker;
use crate::app::{self, Confirm, Question, plain_text};
use crate::i18n::{tr, tr_arg};
use crate::menus;
use crate::preferences::choose_toggle;
use crate::runner::{Front, Runner};
use crate::services::Feature;
use crate::sessions::{SessionId, TerminalId};
use crate::settings::mark_first_run_done;
use crate::terminal;
use crate::welcome::{self, Hint};

/// The most lines that a dialog offers to keep.
pub const MOST_LINES: i32 = 1_000_000;

/// What Kudari asks or tells in a dialog.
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
    Welcome(Welcome),
    /// Whether an AI agent may use Kudari, with the question about it.
    Agent {
        agent: String,
        question: String,
    },
}

/// What the switch for [`Welcome::import`] says, and the text below it.
#[must_use]
pub fn import_switch() -> (String, String) {
    let text = tr(
        "@info",
        "Window size and keyboard shortcuts, plus font and colors of your Konsole profile. These settings are only read, not changed.",
    );
    (tr("@option:check", "Take over settings from Yakuake"), text)
}

/// What the first start asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Welcome {
    /// The shortcut for the window, where Kudari can choose one.
    pub shortcut: Option<String>,
    /// Whether the next keys become the shortcut.
    pub records: bool,
    /// Why the system did not take the shortcut.
    pub refused: Option<String>,
    /// Whether Kudari starts with the session, where it can.
    pub autostart: Option<bool>,
    /// What this desktop lacks.
    pub hints: Vec<Hint>,
    /// Whether to take over the settings of Yakuake and Konsole, where there are any.
    pub import: Option<bool>,
    /// Whether to turn the extension of the desktop on that brings it, for an interface that has one.
    pub extension: Option<bool>,
}

impl Welcome {
    /// Begins with the shortcut that Kudari has already, or with the one of Yakuake.
    #[must_use]
    pub fn new(front: &impl Front) -> Self {
        let shortcut = front.supports(Feature::GlobalShortcut).then(|| {
            let known = [front.toggle(), front.foreign_toggle()];
            let known = known.into_iter().find(|known| !known.is_empty());
            known.unwrap_or_else(|| "F12".to_owned())
        });
        Self {
            shortcut,
            import: front.can_import().then_some(true),
            autostart: front.supports(Feature::Autostart).then_some(true),
            hints: welcome::hints(front),
            ..Self::default()
        }
    }

    /// Takes the keys that the user pressed. Escape leaves the shortcut as it is.
    pub fn recorded(&mut self, sequence: String) {
        if std::mem::take(&mut self.records) && sequence != "Esc" {
            self.refused = None;
            self.shortcut = Some(sequence);
        }
    }

    fn text(&self) -> String {
        let mut text = Vec::new();
        if self.shortcut.is_some() {
            text.push(tr(
                "@info",
                "Kudari slides down and up again with a keyboard shortcut. You can pick another one now:",
            ));
        }
        for hint in &self.hints {
            text.push(hint.text.clone());
            text.extend(hint.line.clone());
        }
        text.join("\n\n")
    }

    /// Does what the user chose. Comes back if the system does not take the shortcut.
    fn done<F: Front>(mut self, runner: &mut Runner<F>, accepted: bool) -> Option<Dialog> {
        let front = runner.front();
        let shortcut = self
            .shortcut
            .as_ref()
            .filter(|keys| accepted && **keys != front.toggle());
        if let Some(Err(refused)) = shortcut.map(|keys| choose_toggle(front, keys)) {
            self.refused = Some(refused);
            return Some(Dialog::Welcome(self));
        }
        if accepted && self.autostart == Some(true) {
            front.set_autostart(true);
        }
        mark_first_run_done(front.store());
        if accepted && self.import == Some(true) {
            front.import();
        }
        runner.reload_settings();
        None
    }
}

impl Dialog {
    /// Asks before the settings of Yakuake and Konsole replace the matching ones. The answer is for the
    /// interface, which then calls [`Runner::import`].
    #[must_use]
    pub fn import() -> Self {
        let (title, text) = app::import_question();
        Self::Question(Question {
            id: 0,
            title,
            text,
            confirm: Confirm::Continue,
        })
    }

    /// Asks for the title of a tab, starting with the one it has.
    pub fn rename<F: Front>(runner: &mut Runner<F>, session: SessionId) -> Self {
        let tab = runner.model().tabs.into_iter().find(|tab| tab.id == session);
        Self::Rename(session, tab.map_or_default(|tab| tab.title))
    }

    /// Asks about an agent, unless the question is no longer open.
    #[must_use]
    pub fn agent<F: Front>(runner: &Runner<F>, agent: &str, asker: Asker) -> Option<Self> {
        Some(Self::Agent {
            agent: agent.to_owned(),
            question: plain_text(&runner.agent_question(agent, asker)?),
        })
    }

    /// Whether the key for it accepts. For the access of an agent, that takes a click: the key may
    /// have been for the terminal, as the question comes on its own.
    #[must_use]
    pub fn takes_return(&self) -> bool {
        !matches!(self, Self::Agent { .. })
    }

    /// Asks how many lines a terminal keeps, starting with those it keeps now.
    #[must_use]
    pub fn history(terminal: TerminalId) -> Self {
        let lines = terminal::backend(terminal).map_or(0, |backend| backend.history_lines());
        Self::History(terminal, i32::try_from(lines).unwrap_or(MOST_LINES).min(MOST_LINES))
    }

    /// The translated title.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::Question(question) => question.title.clone(),
            Self::Rename(..) => action_title("rename-session"),
            Self::History(..) => tr("@title:window", "Adjust Scrollback"),
            Self::TabColor(..) => without_dots(&tr("@action", "Tab Color...")),
            Self::About => "Kudari".to_owned(),
            Self::Welcome(_) => tr("@title", "Welcome to Kudari"),
            Self::Agent { .. } => tr("@title:window", "AI Agent"),
        }
    }

    /// What it says, or what it asks for, in paragraphs.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Question(question) => question.plain_text(),
            Self::Welcome(welcome) => welcome.text(),
            Self::Agent { question, .. } => question.clone(),
            Self::Rename(..) | Self::TabColor(..) => String::new(),
            Self::History(..) => tr("@label:spinbox", "Lines kept in this terminal:"),
            Self::About => format!(
                "{} \u{b7} \u{a9} 2026 Marc Jose \u{b7} MIT\n{}\n\n{}: {}\n{}: {}",
                env!("CARGO_PKG_VERSION"),
                tr("@info:credit", "Kudari started as a rewrite of Yakuake in Rust."),
                tr("@info:credit", "Eike Hein and the Yakuake developers"),
                tr("@info:credit", "Yakuake, the drop-down terminal Kudari grew out of"),
                tr("@info:credit", "The Konsole developers"),
                tr("@info:credit", "Ideas for many terminal options"),
            ),
        }
    }

    /// Takes what the user typed into its field: the title of a tab, or the number of lines, of
    /// which only the digits count.
    pub fn typed(&mut self, text: &str) {
        match self {
            Self::Rename(_, title) => text.clone_into(title),
            Self::History(_, lines) => {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                // Only too many digits are no number, beside none at all.
                let most = if digits.is_empty() { 0 } else { MOST_LINES };
                *lines = digits.parse().unwrap_or(most).min(MOST_LINES);
            }
            _ => {}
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
            Self::Rename(..) | Self::History(..) | Self::TabColor(..) | Self::Welcome(_) => {
                (tr("@action:button", "OK"), false)
            }
            Self::Agent { .. } => (tr("@action:button", "Allow"), false),
            Self::About => return None,
        })
    }

    /// The button that leaves all as it is.
    #[must_use]
    pub fn cancel(&self) -> String {
        match self {
            Self::About => tr("@action:button", "Close"),
            Self::Agent { .. } => tr("@action:button", "Deny"),
            _ => tr("@action:button", "Cancel"),
        }
    }

    /// Does what the user accepted, or tells that they did not. Gives the dialog back that shows
    /// once more.
    fn done<F: Front>(self, runner: &mut Runner<F>, accepted: bool) -> Option<Self> {
        match self {
            Self::Welcome(welcome) => return welcome.done(runner, accepted),
            Self::Question(question) => runner.update(|app| app.answer(question.id, accepted)),
            Self::Agent { agent, .. } => runner.update(|app| app.agent_answered(&agent, accepted)),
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
        None
    }
}

/// The text of an action as the title of its dialog.
#[must_use]
pub fn action_title(action: &str) -> String {
    without_dots(&menus::action_text(action).unwrap_or_default())
}

/// A text without the dots that promise a dialog.
fn without_dots(text: &str) -> String {
    let text = text.trim_end_matches("...").trim_end_matches('\u{2026}');
    text.trim_end().to_owned()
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
    /// Shows a dialog, after those that are open already.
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

    /// Takes the question about an agent back, as the agent went before the answer.
    pub fn withdraw_agent<F: Front>(&mut self, runner: &mut Runner<F>) {
        self.0.retain(|dialog| !matches!(dialog, Dialog::Agent { .. }));
        runner.set_dialog(!self.0.is_empty());
    }

    /// Takes the answer to the one that shows; the next one follows.
    pub fn answer<F: Front>(&mut self, runner: &mut Runner<F>, accepted: bool) {
        if let Some(dialog) = self.0.pop_front() {
            if let Some(again) = dialog.done(runner, accepted) {
                self.0.push_front(again);
            }
            runner.set_dialog(!self.0.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_of_lines_takes_only_digits() {
        let typed = |text: &str| {
            let mut dialog = Dialog::History(1, 5);
            dialog.typed(text);
            dialog
        };
        assert_eq!(typed("1 200x"), Dialog::History(1, 1200));
        assert_eq!(typed(""), Dialog::History(1, 0));
        assert_eq!(typed("99999999999999"), Dialog::History(1, MOST_LINES));
        let mut rename = Dialog::Rename(2, "old".into());
        rename.typed("new");
        assert_eq!(rename, Dialog::Rename(2, "new".into()));
    }

    #[test]
    fn the_dialog_about_kudari_names_the_version() {
        assert!(Dialog::About.text().starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn a_title_promises_no_dialog() {
        for text in ["Rename...", "Rename\u{2026}", "Rename \u{2026}", "Rename"] {
            assert_eq!(without_dots(text), "Rename");
        }
        assert!(!action_title("file_print").contains('\u{2026}'));
        assert_eq!(action_title("no such action"), "");
    }

    #[test]
    fn sizes_have_the_unit_that_suits_them() {
        let texts = [0, 1023, 1536, 20 << 20, 3 << 30, 5 << 40].map(size_text);
        let texts = texts.map(|text| text.replace("iB", "B"));
        assert_eq!(texts, ["0 B", "1023 B", "1.5 KB", "20 MB", "3.0 GB", "5120 GB"]);
    }
}
