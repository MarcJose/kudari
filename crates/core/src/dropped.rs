// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What becomes of files that were dropped on a terminal: their paths, or what the user picks in a menu.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::app::App;
use crate::menus;
use crate::sessions::TerminalId;
use crate::terminal;
use crate::transfer::How;

/// The files that the menu is about, and where they were dropped.
#[derive(Default)]
pub struct Dropped(Option<(TerminalId, Vec<String>)>);

impl Dropped {
    /// Types the paths, or addresses of something else, quoted for the shell of the terminal, or gives
    /// the menu that asks what to do with them, if the settings want that.
    pub fn take(&mut self, app: &App, terminal: TerminalId, paths: Vec<String>) -> Option<Value> {
        // A name with a line break would fall into two, and no shell takes it safely.
        let safe = |path: &String| !path.is_empty() && !path.chars().any(char::is_control);
        let paths: Vec<String> = paths.into_iter().filter(safe).collect();
        if paths.is_empty() || !app.accepts_keyboard(terminal) {
            return None;
        }
        let backend = terminal::backend(terminal)?;
        if app.settings().drop_urls_as_text {
            let quoted: Vec<_> = paths.iter().filter_map(|path| backend.quote_path(path)).collect();
            if !quoted.is_empty() {
                backend.write_user_input(quoted.join(" ").into_bytes());
            }
            return None;
        }
        let folder = matches!(paths.as_slice(), [path] if Path::new(path).is_dir());
        let brings = paths.iter().all(|path| Path::new(path).is_absolute()) && backend.working_directory().is_some();
        self.0 = Some((terminal, paths));
        Some(menus::drop_menu(folder, brings))
    }

    /// Does what the user picked in the menu of [`Self::take`].
    pub fn bring(&mut self, app: &App, what: &str) {
        let Some((terminal, paths)) = self.0.take() else {
            return;
        };
        // The menu can stay open while the keyboard of the terminal gets locked.
        let types = app.accepts_keyboard(terminal);
        match what {
            "paste" | "change" if types => terminal::send_paths(terminal, &paths.join("\n"), what == "change"),
            _ => {
                if let Some(how) = How::named(what) {
                    terminal::bring(terminal, paths.into_iter().map(PathBuf::from).collect(), how);
                }
            }
        }
    }
}
