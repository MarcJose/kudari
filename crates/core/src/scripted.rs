// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What an interface offers to scripts, whichever way of the platform they come.

use crate::app::{App, Effect};
use crate::driver::Terminals;

/// The app of an interface, for a script that changes it.
pub trait Scripted {
    fn app(&self) -> &App;

    fn app_mut(&mut self) -> &mut App;

    /// Carries out what a change of the app needs.
    fn apply(&mut self, effects: Vec<Effect>);

    /// Whether a window of Kudari has the focus.
    fn has_focus(&self) -> bool;

    /// Opens the window, or closes it.
    fn toggle_window(&mut self) {
        let has_focus = self.has_focus();
        let effects = self.app_mut().toggle_window(has_focus);
        self.apply(effects);
    }
}

impl dyn Scripted + '_ {
    /// Changes the app, carries out what that needs, and gives what came of it.
    pub fn change<T>(&mut self, change: impl FnOnce(&mut App, &Terminals) -> (T, Vec<Effect>)) -> T {
        let has_focus = self.has_focus();
        let (result, effects) = change(self.app_mut(), &Terminals { has_focus });
        self.apply(effects);
        result
    }

    /// Changes the app where nothing comes of it.
    pub fn update(&mut self, change: impl FnOnce(&mut App) -> Vec<Effect>) {
        self.change(|app, _| ((), change(app)));
    }
}
