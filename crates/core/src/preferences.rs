// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window with the settings, for an interface that shows it in its own controls: the page that
//! is open, what the search found, the texts that the user writes, and the shortcut that waits for
//! its keys. What the pages hold is in [`crate::pages`].

use std::collections::HashMap;
use std::ops::RangeInclusive;

use serde_json::Value;

use crate::actions;
use crate::driver::{self, HistoryMemory};
use crate::i18n::tr;
use crate::menus::action_text;
use crate::pages::{self, Control, Note, Row, Surroundings};
use crate::runner::{Front, Runner};
use crate::search::{self, Hit, SHORTCUTS};
use crate::services::{Feature, GlobalShortcut, Startup};
use crate::surface::{Surface, Toolkit};

/// The shortcut that works from anywhere, which is no action of the window.
pub const TOGGLE: &str = "toggle-window-state";

/// What an open window with the settings remembers, apart from the settings themselves.
pub struct Preferences {
    page: &'static str,
    query: String,
    hits: Vec<Hit>,
    /// What the search found, until the interface no longer marks it.
    found: Option<String>,
    /// What the user is writing. Each counts once its field is done.
    drafts: HashMap<&'static str, Draft>,
    /// The action that takes the next keys as its shortcut.
    records: Option<&'static str>,
    /// Why the system did not take the last shortcut from anywhere.
    refused: Option<String>,
}

/// What a field has that the user is still writing.
struct Draft {
    text: String,
    /// Where it is a number, those that it may be.
    range: Option<RangeInclusive<i32>>,
}

impl Draft {
    /// The setting that it makes, if any.
    fn value(self) -> Option<String> {
        let Some(range) = self.range else {
            return Some(self.text);
        };
        // Nothing stands for 0, and only too many digits are no number then.
        let number = if self.text.is_empty() {
            Some(0).filter(|none| range.contains(none))?
        } else {
            self.text.parse().unwrap_or(i32::MAX)
        };
        Some(number.clamp(*range.start(), *range.end()).to_string())
    }
}

impl Preferences {
    /// With a page as [`crate::app::Effect::OpenSettings`] names it, or the first one.
    #[must_use]
    pub fn new(page: Option<&str>) -> Self {
        let mut new = Self {
            page: "window",
            query: String::new(),
            hits: Vec::new(),
            found: None,
            drafts: HashMap::new(),
            records: None,
            refused: None,
        };
        if let Some(page) = page {
            new.open(page);
        }
        new
    }

    /// The ids and the titles of the pages, with the shortcuts as the last one.
    #[must_use]
    pub fn pages() -> Vec<(&'static str, String)> {
        let shortcuts = (SHORTCUTS, tr("@title Preferences page name", "Shortcuts"));
        pages::titles().into_iter().chain([shortcuts]).collect()
    }

    /// The page that is open: one of [`pages::IDS`], or [`SHORTCUTS`].
    #[must_use]
    pub fn page(&self) -> &'static str {
        self.page
    }

    /// Opens a page. One that does not exist changes nothing.
    pub fn open(&mut self, page: &str) {
        let known = pages::IDS.into_iter().chain([SHORTCUTS]).find(|known| *known == page);
        if let Some(page) = known {
            self.page = page;
            self.records = None;
            self.refused = None;
        }
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// What the search has, the best match first.
    #[must_use]
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// The user changed the text of the search.
    pub fn search(&mut self, query: String, around: &dyn Surroundings) {
        let global = around.services().supports(Feature::GlobalShortcut);
        self.hits = search::settings(&query, around);
        self.hits.retain(|hit| global || hit.key != TOGGLE);
        self.query = query;
    }

    /// Opens the page with a hit and marks what was found there. The search is over then.
    pub fn choose(&mut self, hit: usize) {
        let Some(hit) = self.hits.get(hit).cloned() else {
            return;
        };
        self.open(hit.page);
        self.found = Some(hit.key).filter(|key| !key.is_empty());
        self.query.clear();
        self.hits.clear();
    }

    /// The key of the row or the shortcut that the search found, or `group-` with the number of a
    /// group on its page.
    #[must_use]
    pub fn found(&self) -> Option<&str> {
        self.found.as_deref()
    }

    /// The user saw what was found.
    pub fn unmark(&mut self) {
        self.found = None;
    }

    /// The text of a field: what the user wrote so far, or else the setting.
    #[must_use]
    pub fn text(&self, key: &str, values: &Values) -> String {
        let draft = self.drafts.get(key).map(|draft| draft.text.clone());
        draft.unwrap_or_else(|| values.text(key))
    }

    /// The user writes the text of a setting.
    pub fn write(&mut self, key: &'static str, text: String) {
        self.drafts.insert(key, Draft { text, range: None });
    }

    /// The user writes a number, of which only the digits count.
    pub fn write_number(&mut self, key: &'static str, text: &str, range: RangeInclusive<i32>) {
        let draft = Draft {
            text: text.chars().filter(char::is_ascii_digit).collect(),
            range: Some(range),
        };
        self.drafts.insert(key, draft);
    }

    /// Whether the user wrote something that does not count yet.
    #[must_use]
    pub fn writes(&self, key: &str) -> bool {
        self.drafts.contains_key(key)
    }

    /// Takes over what is done: that of one field, or of all of them, as before the window closes.
    pub fn written<T: Toolkit>(&mut self, key: Option<&str>, surface: &mut Surface<T>) {
        let done: Vec<_> = self
            .drafts
            .extract_if(|draft, _| key.is_none_or(|key| key == *draft))
            .collect();
        for (key, draft) in done {
            if let Some(value) = draft.value() {
                surface.runner.set_setting(key, &value);
            }
        }
    }

    /// Makes a number larger or smaller, from what its field has.
    pub fn step<T: Toolkit>(&mut self, key: &str, by: i32, range: RangeInclusive<i32>, surface: &mut Surface<T>) {
        self.written(Some(key), surface);
        let number = Values::new(&surface.runner).number(key).saturating_add(by);
        let number = number.clamp(*range.start(), *range.end());
        surface.runner.set_setting(key, &number.to_string());
    }

    /// Turns what a switch stands for.
    pub fn turn<T: Toolkit>(turn: Turn, surface: &mut Surface<T>) {
        match turn {
            Turn::Setting(key, value) => surface.runner.set_setting(key, &value),
            Turn::Autostart(on) => {
                surface.runner.front().set_autostart(on);
            }
        }
    }

    /// The action that waits for keys.
    #[must_use]
    pub fn records(&self) -> Option<&'static str> {
        self.records
    }

    /// Lets an action wait for keys, or no longer.
    pub fn record(&mut self, action: &'static str) {
        self.records = (self.records != Some(action)).then_some(action);
        self.refused = None;
    }

    /// The user pressed the keys that the action waits for.
    pub fn recorded<T: Toolkit>(&mut self, sequence: String, surface: &mut Surface<T>) {
        if let Some(action) = self.records.take() {
            self.set_shortcut(action, &[sequence], surface);
        }
    }

    /// Why the system did not take the last shortcut from anywhere.
    #[must_use]
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// Gives an action other shortcuts. The system may refuse the one from anywhere.
    pub fn set_shortcut<T: Toolkit>(&mut self, action: &str, sequences: &[String], surface: &mut Surface<T>) {
        self.refused = None;
        let front = surface.runner.front();
        if action != TOGGLE {
            actions::set_sequences(front.store(), action, sequences);
            surface.apply_settings();
            return;
        }
        let sequence = sequences.first().map_or("", String::as_str);
        self.refused = choose_toggle(front, sequence).err();
    }
}

/// Gives Kudari the shortcut from anywhere.
///
/// # Errors
///
/// The text tells the user why the system did not take it.
pub fn choose_toggle(system: &(impl GlobalShortcut + ?Sized), sequence: &str) -> Result<(), String> {
    if system.set_toggle(sequence) {
        return Ok(());
    }
    Err(if system.supports_toggle(sequence) {
        tr("@info", "Another program already uses this shortcut.")
    } else {
        tr("@info", "This key cannot be used as a global shortcut.")
    })
}

/// A row of the page with the shortcuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub action: &'static str,
    pub title: String,
    pub sequences: Vec<String>,
    /// Those that it has at first. Nothing for [`TOGGLE`], which always has one.
    pub usual: Option<Vec<String>>,
}

/// All shortcuts: the one from anywhere first, where Kudari can choose it.
pub fn shortcuts<F: Front>(front: &F) -> Vec<Shortcut> {
    let title = |action: &str| action_text(action).unwrap_or_else(|| action.to_owned());
    let toggle = front.supports(Feature::GlobalShortcut).then(|| Shortcut {
        action: TOGGLE,
        title: title(TOGGLE),
        sequences: Some(front.toggle())
            .filter(|keys| !keys.is_empty())
            .into_iter()
            .collect(),
        usual: None,
    });
    let all = actions::DEFAULT_SHORTCUTS.iter().map(|(action, _)| Shortcut {
        action,
        title: title(action),
        sequences: actions::sequences(front.store(), action),
        usual: Some(
            actions::defaults(front.store(), action)
                .iter()
                .map(ToString::to_string)
                .collect(),
        ),
    });
    toggle.into_iter().chain(all).collect()
}

/// What a switch does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    Setting(&'static str, String),
    Autostart(bool),
}

/// What the rows of a page show now.
pub struct Values {
    settings: Value,
    locked: Vec<&'static str>,
    history: HistoryMemory,
}

impl Values {
    /// Takes them from the settings as they are now. After each change, the interface makes new
    /// ones.
    pub fn new<F: Front>(runner: &Runner<F>) -> Self {
        let settings = runner.settings();
        let lines = usize::try_from(settings.history_lines).unwrap_or(0);
        Self {
            settings: settings.to_config_json(),
            locked: pages::locked(settings),
            history: driver::history_memory(runner.app(), lines),
        }
    }

    /// A value as the settings store it.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        match self.settings.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }

    /// The value of a setting that is a number.
    #[must_use]
    pub fn number(&self, key: &str) -> i32 {
        let number = self.settings.get(key).and_then(Value::as_i64);
        number.and_then(|number| i32::try_from(number).ok()).unwrap_or(0)
    }

    /// Whether a switch is on.
    #[must_use]
    pub fn is_on(&self, key: &str) -> bool {
        self.settings.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// Whether a row has an effect at the moment.
    #[must_use]
    pub fn works(&self, key: &str) -> bool {
        !self.locked.contains(&key)
    }

    /// Whether the switch of a row is on, and what turns it, where that works.
    #[must_use]
    pub fn turn(&self, row: &Row, startup: &(impl Startup + ?Sized)) -> (bool, Option<Turn>) {
        let key = row.key;
        let (is_on, turns, works) = match &row.control {
            Control::Autostart => {
                let is_on = startup.autostart();
                let free = startup.autostart_note().is_empty();
                (is_on, Turn::Autostart(!is_on), free)
            }
            Control::OptionalColor { fallback } => {
                let has = !self.text(key).is_empty();
                let turned = if has { "" } else { *fallback };
                (has, Turn::Setting(key, turned.to_owned()), self.works(key))
            }
            control => {
                let is_on = self.is_on(key);
                let inverted = *control == Control::Switch { inverted: true };
                let turns = Turn::Setting(key, (!is_on).to_string());
                (is_on != inverted, turns, self.works(key))
            }
        };
        (is_on, works.then_some(turns))
    }

    /// The text below the label of a row: its description and what its notes say now.
    #[must_use]
    pub fn below(&self, row: &Row, startup: &(impl Startup + ?Sized)) -> String {
        let notes = row.notes.iter().filter_map(|note| match note {
            Note::Autostart => Some(startup.autostart_note()),
            note => self.note(note),
        });
        let lines = std::iter::once(row.description.clone()).chain(notes);
        lines.filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// What a note says now, if anything. [`Note::Autostart`] asks the system, so that is left to
    /// the interface.
    #[must_use]
    pub fn note(&self, note: &Note) -> Option<String> {
        match note {
            Note::Text(text) => Some(text.clone()),
            Note::HistoryEach(text) => Some(text.replace("%1", &size_text(self.history.each))),
            Note::HistoryAll(text) => Some(text.replace("%1", &size_text(self.history.all))),
            Note::HistoryWarning(text) => self.history.warn.then(|| text.clone()),
            Note::Autostart => None,
        }
    }
}

/// The size of memory, in a unit that fits.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    let mut size = bytes as f64;
    let mut name = "B";
    for unit in ["KB", "MB", "GB"] {
        if size < 1024.0 {
            break;
        }
        size /= 1024.0;
        name = unit;
    }
    if size < 10.0 && name != "B" {
        format!("{size:.1} {name}")
    } else {
        format!("{size:.0} {name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Session(&'static str);

    impl Startup for Session {
        fn autostart(&self) -> bool {
            true
        }

        fn autostart_note(&self) -> String {
            self.0.to_owned()
        }
    }

    fn row(key: &'static str, control: Control) -> Row {
        Row {
            key,
            label: "Color\u{a0}:".to_owned(),
            description: "First.".to_owned(),
            control,
            notes: vec![Note::Autostart, Note::Text("Last.".to_owned())],
        }
    }

    #[test]
    fn a_switch_knows_what_turns_it() {
        let values = Values {
            settings: serde_json::json!({"On": true, "Off": false, "Color": "#102030", "None": ""}),
            locked: vec!["Off"],
            history: HistoryMemory::default(),
        };
        let turn = |key, control| values.turn(&row(key, control), &Session(""));
        let set = |key, value: &str| Some(Turn::Setting(key, value.to_owned()));
        let color = Control::OptionalColor { fallback: "#ffffff" };
        assert_eq!(
            turn("On", Control::Switch { inverted: false }),
            (true, set("On", "false"))
        );
        assert_eq!(
            turn("On", Control::Switch { inverted: true }),
            (false, set("On", "false"))
        );
        assert_eq!(
            turn("Off", Control::Switch { inverted: false }),
            (false, None),
            "locked"
        );
        assert_eq!(turn("Color", color.clone()), (true, set("Color", "")));
        assert_eq!(turn("None", color), (false, set("None", "#ffffff")));
        assert_eq!(turn("", Control::Autostart), (true, Some(Turn::Autostart(false))));
        let fixed = values.turn(&row("", Control::Autostart), &Session("Set by the system."));
        assert_eq!(fixed, (true, None));
    }

    #[test]
    fn a_row_has_its_notes_below_and_no_colon() {
        let values = Values {
            settings: Value::Null,
            locked: Vec::new(),
            history: HistoryMemory::default(),
        };
        let row = row("", Control::Info);
        assert_eq!(row.title(), "Color", "as in French");
        let other = Row {
            label: "Title (%d: directory):".to_owned(),
            ..row.clone()
        };
        assert_eq!(other.title(), "Title (%d: directory)");
        assert_eq!(values.below(&row, &Session("")), "First.\nLast.");
        assert_eq!(values.below(&row, &Session("Second.")), "First.\nSecond.\nLast.");
    }

    #[test]
    fn a_number_that_is_done_lies_between_its_ends() {
        let done = |text: &str| {
            let draft = Draft {
                text: text.to_owned(),
                range: Some(5..=90),
            };
            draft.value()
        };
        assert_eq!(done("3").as_deref(), Some("5"));
        assert_eq!(done("42").as_deref(), Some("42"));
        assert_eq!(done("99999999999").as_deref(), Some("90"));
        assert_eq!(done(""), None);
    }

    #[test]
    fn a_size_has_a_unit_that_fits() {
        let texts = [0, 1023, 1536, 20 << 20, 3 << 30, 5 << 40].map(size_text);
        assert_eq!(texts, ["0 B", "1023 B", "1.5 KB", "20 MB", "3.0 GB", "5120 GB"]);
    }

    #[test]
    fn a_page_opens_by_its_id() {
        assert_eq!(Preferences::new(None).page(), "window");
        assert_eq!(Preferences::new(Some("no such page")).page(), "window");
        let mut open = Preferences::new(Some(SHORTCUTS));
        assert_eq!(open.page(), SHORTCUTS);
        open.record("edit_copy");
        assert_eq!(open.records(), Some("edit_copy"));
        open.record("edit_copy");
        assert_eq!(open.records(), None, "a second click ends it");
        open.record("edit_copy");
        open.open("security");
        assert_eq!((open.page(), open.records()), ("security", None));
        let ids: Vec<_> = Preferences::pages().into_iter().map(|(id, _)| id).collect();
        assert!(ids.iter().all(|id| Preferences::new(Some(id)).page() == *id));
        assert_eq!(ids.len(), pages::IDS.len() + 1);
    }
}
