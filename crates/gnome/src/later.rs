// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What waits for its time in the main loop of GTK.

use std::time::Duration;

use gtk::glib;

/// Something that comes later, unless it is dropped before.
pub struct Later(Option<glib::SourceId>);

impl Later {
    pub fn new(wait: Duration, then: impl FnOnce() + 'static) -> Self {
        Self(Some(glib::timeout_add_local_once(wait, then)))
    }

    /// It came, so there is nothing left to take back.
    pub fn came(&mut self) {
        self.0 = None;
    }
}

impl Drop for Later {
    fn drop(&mut self) {
        if let Some(source) = self.0.take() {
            source.remove();
        }
    }
}
