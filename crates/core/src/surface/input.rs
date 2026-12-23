// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keyboard, input methods and the focus.

use std::time::Instant;

use super::{Surface, Toolkit};
use crate::input::{Key, Modifiers};
use crate::menus::States;
use crate::view::{Effect, Physical};
use crate::{shortcuts, terminal};

impl<T: Toolkit> Surface<T> {
    /// A key went down, which types `text`. It runs its shortcut or goes to the active terminal.
    pub fn key(&mut self, key: Key, physical: Physical, held: Modifiers, text: &str) {
        // Not every toolkit has a key of its own for it.
        let key = if key == Key::Tab && held.contains(Modifiers::SHIFT) {
            Key::Backtab
        } else {
            key
        };
        self.touched(held);
        if !self.shortcut(key, held, text.chars().next()) {
            self.type_key(key, physical, held, text);
        }
    }

    /// The user pressed a key, so the answer shows at once. [`Self::key`] does this itself.
    pub fn touched(&mut self, held: Modifiers) {
        let now = Instant::now();
        self.blink.wake(now);
        self.pace.input(now);
        self.glide = None;
        self.redraw = true;
        self.hover(held);
    }

    /// Runs the shortcut of a key, if it has one; `typed` as for
    /// [`crate::shortcuts::Shortcuts::action`].
    pub fn shortcut(&mut self, key: Key, held: Modifiers, typed: Option<char>) -> bool {
        let Some(action) = self.shortcuts.action(held, key, typed).map(str::to_owned) else {
            return false;
        };
        let checked = !self.runner.action_states().state(&action).0;
        self.runner.trigger(&action, checked);
        true
    }

    /// The same while a field for text has the keyboard, which keeps the keys that it needs itself; see
    /// [`shortcuts::writes`].
    pub fn shortcut_beside(&mut self, key: Key, held: Modifiers, typed: Option<char>) -> bool {
        !shortcuts::writes(held, key) && self.shortcut(key, held, typed)
    }

    /// Gives a key to the active terminal, whatever shortcut it has.
    pub fn type_key(&mut self, key: Key, physical: Physical, held: Modifiers, text: &str) {
        let Some(id) = self.active else {
            return;
        };
        if self.runner.app().accepts_keyboard(id) {
            self.on(id, |terminal, at| terminal.pane.key(at, key, physical, held, text));
        } else if !held.intersects(Modifiers::SHIFT | Modifiers::ALT | Modifiers::CONTROL) {
            self.blocked(id);
        }
    }

    /// A key went up, with `held` still down.
    pub fn key_up(&mut self, held: Modifiers) {
        if let Some(id) = self.active {
            self.show_hints(id, false);
        }
        self.hover(held);
    }

    /// The text that an input method composes, which shows at the cursor; empty at its end.
    pub fn compose(&mut self, text: &str) {
        text.clone_into(&mut self.preedit);
        self.redraw = true;
    }

    /// The text that an input method composed.
    pub fn commit(&mut self, text: &str) {
        self.touched(Modifiers::NONE);
        if let Some(id) = self.active {
            self.on(id, |terminal, at| {
                let mut left = terminal.pane.commit(at, text);
                left.push(Effect::Repaint);
                left
            });
        }
    }

    /// The text of dropped files, as the shell takes it, or a dropped text.
    pub fn dropped(&mut self, text: &str) {
        if let Some(id) = self.active.filter(|id| self.runner.app().accepts_keyboard(*id)) {
            terminal::send_paths(id, text, false);
        }
    }

    /// The surface got the keyboard or lost it.
    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        self.blink.wake(Instant::now());
        if let Some(id) = self.active {
            self.act(id, |pane, at| pane.focus(at, focused));
        }
    }

    /// Whether a window of Kudari has the keyboard, be it with the surface or another one.
    pub fn set_foreground(&mut self, foreground: bool) {
        if std::mem::replace(&mut self.foreground, foreground) == foreground {
            return;
        }
        self.redraw = true;
        if !foreground {
            self.let_go();
            self.runner.focus_lost();
        }
    }
}
