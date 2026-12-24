// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search bar of a terminal, for an interface that shows it in its own controls.

use crate::pane::Search;
use crate::sessions::TerminalId;
use crate::surface::{Surface, Toolkit, Way};

/// A switch of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Case,
    Expression,
    Highlight,
}

/// What stands in the search bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finder {
    /// The terminal that it searches.
    pub terminal: TerminalId,
    pub text: String,
    pub how: Search,
    /// The text is not there.
    pub failed: bool,
}

impl Finder {
    /// An empty search, which highlights all matches.
    #[must_use]
    pub fn new(terminal: TerminalId) -> Self {
        let how = Search {
            case_sensitive: false,
            regular_expression: false,
            highlight_all: true,
        };
        Self {
            terminal,
            text: String::new(),
            how,
            failed: false,
        }
    }

    /// The user changed the text.
    pub fn typed<T: Toolkit>(&mut self, surface: &mut Surface<T>, text: String) {
        if self.text != text {
            self.text = text;
            self.find(surface, Way::Typed);
        }
    }

    /// Goes to the match that lies next in this direction, and notes whether there is one.
    pub fn find<T: Toolkit>(&mut self, surface: &mut Surface<T>, way: Way) {
        let near = surface.find(self.terminal, &self.text, self.how, way);
        // Nothing so near: the whole history decides.
        let found = near.or_else(|| surface.find(self.terminal, &self.text, self.how, Way::Backwards));
        self.failed = found == Some(false);
    }

    #[must_use]
    pub fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::Case => self.how.case_sensitive,
            Switch::Expression => self.how.regular_expression,
            Switch::Highlight => self.how.highlight_all,
        }
    }

    /// Turns a switch on or off, and searches anew.
    pub fn switch<T: Toolkit>(&mut self, surface: &mut Surface<T>, switch: Switch) {
        let on = !self.is_on(switch);
        match switch {
            Switch::Case => self.how.case_sensitive = on,
            Switch::Expression => self.how.regular_expression = on,
            Switch::Highlight => self.how.highlight_all = on,
        }
        self.find(surface, Way::Forwards);
    }
}
