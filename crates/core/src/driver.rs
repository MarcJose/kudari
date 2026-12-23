// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Brings the app and the programs in the terminals together, as every front end needs it:
//! starts and ends the programs, follows their titles and their output, and carries out what
//! the app asks for as far as that takes nothing but them and the [`Services`] of the platform.
//! A front end shows the rest. Everything here belongs on the thread of the user interface.

use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use crate::agent;
use crate::app::{App, Effect, Host, Status, TerminalCommand};
use crate::colors;
use crate::input::prepare_paste;
use crate::services::{Clipboard, Services};
use crate::sessions::TerminalId;
use crate::settings::{Changes, Settings, Store};
use crate::stats;
use crate::terminal::{self, Backend, Copied, Options};
use crate::theme;

/// The terminals of this process, for the app.
#[derive(Clone, Copy, Debug)]
pub struct Terminals {
    /// Whether a window of Kudari, such as a menu or dialog, has the focus.
    pub has_focus: bool,
}

impl Host for Terminals {
    fn working_directory(&self, terminal: TerminalId) -> Option<PathBuf> {
        terminal::backend(terminal)?.working_directory()
    }

    fn has_focus(&self) -> bool {
        self.has_focus
    }

    fn terminal(&self, terminal: TerminalId) -> Option<Arc<dyn agent::Terminal>> {
        terminal::backend(terminal).map(|backend| backend as Arc<dyn agent::Terminal>)
    }
}

/// Starts the programs of the terminals that are new in the app.
pub fn start_terminals(app: &mut App) {
    let (cell_width, cell_height) = app.cell();
    let mut started = Vec::new();
    for start in app.pending_starts() {
        let (columns, lines) = terminal::grid_size(start.rect.width, start.rect.height, cell_width, cell_height);
        let (width, height) = (cell_width as u16, cell_height as u16);
        let shell = start.shell.as_deref();
        match terminal::start(start.terminal, columns, lines, width, height, start.directory, shell) {
            Ok(()) => started.push(start.terminal),
            Err(error) => {
                eprintln!("kudari: could not start a shell: {error}");
                app.start_failed(start.terminal, error);
            }
        }
    }
    app.started(&started);
}

/// The output of a terminal changed.
pub fn output(app: &mut App, terminal: TerminalId) -> Vec<Effect> {
    if let Some(backend) = terminal::backend(terminal) {
        restart_silence(&backend);
    }
    app.terminal_output(terminal)
}

/// The program of a terminal ended: the terminal closes, unless the program failed before anyone
/// used it.
pub fn exited(app: &mut App, terminal: TerminalId) -> Vec<Effect> {
    match terminal::backend(terminal).and_then(|backend| backend.failure()) {
        Some(reason) => app.terminal_gave_up(terminal, reason),
        None => app.terminal_exited(terminal),
    }
}

/// The time of the last output starts again.
fn restart_silence(backend: &Backend) {
    *backend.last_output.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
}

/// A program copied text with OSC 52: it goes to the clipboard, unless the settings let only
/// the terminal in front copy and this one is not.
pub fn copied(
    app: &mut App,
    terminal: TerminalId,
    copied: Copied,
    has_focus: bool,
    clipboard: &dyn Clipboard,
) -> Vec<Effect> {
    let target = copied.target;
    let Some(text) = copied.take() else {
        return Vec::new();
    };
    if app.may_copy(terminal, has_focus) {
        clipboard.copy(&text, target);
        Vec::new()
    } else {
        app.copy_refused(terminal, Instant::now())
    }
}

/// What a history takes, in bytes, for the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryMemory {
    /// For a terminal as wide as the active one.
    pub each: u64,
    /// For the terminals open now.
    pub all: u64,
    /// That is more than a quarter of the memory of the computer.
    pub warn: bool,
}

/// What a history of `lines` lines takes.
#[must_use]
pub fn history_memory(app: &App, lines: usize) -> HistoryMemory {
    let columns = app
        .active_terminal()
        .and_then(terminal::backend)
        .map_or(80, |backend| backend.size().0);
    let each = terminal::history_bytes(lines, columns);
    let all = each.saturating_mul(app.stack().all_terminals().len().max(1) as u64);
    HistoryMemory {
        each,
        all,
        warn: terminal::history_too_big(all, crate::process::total_memory()),
    }
}

/// Brings the titles, the badges and the monitors up to date. Due after
/// [`poll_interval`](App::poll_interval).
pub fn poll(app: &mut App) -> Vec<Effect> {
    let terminals = app.stack().all_terminals();
    let mut effects = Vec::new();
    // The badge follows the directory and the program here rather than in every frame; a
    // terminal whose badge changed paints it anew.
    if let Some(badge) = terminal::options().and_then(|options| options.badge) {
        let changed = terminals.iter().copied().filter(|terminal| {
            terminal::backend(*terminal).is_some_and(|backend| backend.refresh_badge(&badge.format))
        });
        effects.extend(changed.map(Effect::Repaint));
    }
    let format = app.settings().title_format.clone();
    let statuses: Vec<Status> = terminals
        .into_iter()
        .filter_map(|terminal| {
            let backend = terminal::backend(terminal)?;
            let quiet_for = backend
                .last_output
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .elapsed();
            let session = app.stack().session_for_terminal(terminal).unwrap_or_default();
            let (title, busy) = backend.status(&format, session);
            Some(Status {
                terminal,
                title,
                busy,
                quiet_for,
            })
        })
        .collect();
    effects.extend(app.poll(&statuses, Instant::now()));
    effects
}

/// Whether the output of any terminal goes to a file, which takes more frequent polls.
#[must_use]
pub fn auto_saves(app: &App) -> bool {
    app.stack().all_terminals().into_iter().any(|terminal| {
        terminal::backend(terminal).is_some_and(|backend| backend.auto_save.lock().is_ok_and(|path| path.is_some()))
    })
}

/// Carries out `effect`, or returns what is left of it for the front end to show.
#[must_use]
pub fn carry_out(app: &App, effect: Effect, services: &dyn Services) -> Option<Effect> {
    match effect {
        Effect::Stop(terminal) => terminal::stop(terminal),
        Effect::Notify { event, text } => {
            if !services.notify(event, &text) {
                return Some(Effect::Notify { event, text });
            }
        }
        Effect::RestartSilence(terminal) => {
            if let Some(backend) = terminal::backend(terminal) {
                restart_silence(&backend);
            }
        }
        Effect::AutoSave => {
            for terminal in app.stack().all_terminals() {
                terminal::auto_save(terminal);
            }
        }
        Effect::Terminal { terminal, command } => return run(app, terminal, command, services),
        left => return Some(left),
    }
    None
}

/// What only the program of a terminal can do. What takes a dialog is left to the front end.
fn run(app: &App, terminal: TerminalId, command: TerminalCommand, services: &dyn Services) -> Option<Effect> {
    let backend = terminal::backend(terminal)?;
    match command {
        TerminalCommand::MouseTracking(enabled) => backend.set_tracks_mouse(enabled),
        TerminalCommand::OpenFolder => {
            // The focus plays no part in where a terminal is.
            if let Some(directory) = App::folder_of(terminal, &Terminals { has_focus: false }) {
                services.open_url(&directory.to_string_lossy());
            }
        }
        TerminalCommand::WebSearch => {
            let text = backend.lock().selection_to_string();
            if let Some(text) = text {
                services.web_search(&text, &app.settings().web_search_url);
            }
        }
        TerminalCommand::Reset => {
            backend.reset();
            return Some(Effect::Repaint(terminal));
        }
        TerminalCommand::AutoSave(false) => {
            *backend.auto_save.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        TerminalCommand::Paste(text) => {
            let prepared = prepare_paste(&text, backend.bracketed_paste());
            backend.write_user_input(prepared.into_bytes());
        }
        TerminalCommand::AdjustHistory
        | TerminalCommand::SaveOutput
        | TerminalCommand::Print
        | TerminalCommand::AutoSave(true) => return Some(Effect::Terminal { terminal, command }),
    }
    None
}

/// The user chose a file for the output of a terminal: for what is there now, or from now on.
pub fn file_chosen(terminal: TerminalId, onwards: bool, path: PathBuf) {
    let Some(backend) = terminal::backend(terminal) else {
        return;
    };
    if onwards {
        *backend.auto_save.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
    } else if let Err(error) = backend.save_output(&path) {
        eprintln!("kudari: could not save the output: {error}");
    }
}

/// What the settings of the terminals change all at once, at the start and when the desktop
/// changed its colors.
const TERMINALS: Changes = Changes {
    tray: false,
    graphics: false,
    skin: false,
    palette: true,
    keys: true,
    scrollbar: true,
    blur: true,
    drawn: true,
};

/// Applies the settings of the terminals, their colors among them, and the blur: at the start
/// and when the desktop changed its colors. Returns a repaint of every terminal, as one that
/// is idle would show them only after its next output.
#[must_use]
pub fn apply_settings(app: &App, services: &dyn Services) -> Vec<Effect> {
    apply(app, TERMINALS, services)
}

/// Takes the settings anew from `store` and carries out only what changed with them: a slider
/// or a number field changes them at every step. Returns what changed, for what only the
/// interface has, and what it is to show, in order.
pub fn reload_settings(app: &mut App, store: &dyn Store, services: &dyn Services) -> (Changes, Vec<Effect>) {
    stats::count(stats::Count::SettingsReloaded);
    let old = app.replace_settings(Settings::load(store));
    let changes = Changes::between(&old, app.settings());
    if changes.tray {
        services.set_tray_visible(app.settings().show_systray_icon);
    }
    let mut effects = apply(app, changes, services);
    if app.screen_changed(&old) {
        effects.push(Effect::UpdateWorkArea);
    }
    effects.extend([Effect::PublishSettings, Effect::Publish]);
    if app.agent_rights_changed(&old) {
        effects.extend(app.forget_agents());
    }
    (changes, effects)
}

/// Applies what `changes` names of the terminals: the palette, the key table and the terminals
/// only where their part of the settings did.
fn apply(app: &App, changes: Changes, services: &dyn Services) -> Vec<Effect> {
    let settings = app.settings();
    if changes.palette {
        // A change of the scheme changes the palette, and the terminal colors follow it then.
        services.set_color_scheme(&settings.color_scheme);
        if let Some(scheme) = theme::terminal_scheme(services, &settings.skin) {
            colors::set_scheme(scheme);
        }
    }
    if changes.scrollbar {
        terminal::set_scrollbar_visible(settings.scroll_bar_position != "hidden");
    }
    if changes.blur {
        services.set_blur(settings.blurs_behind());
    }
    let before = terminal::options();
    let keys = before
        .as_ref()
        .filter(|_| !changes.keys)
        .map(|before| before.key_rules.clone());
    let options = match keys {
        Some(keys) => Options::from_settings_with_keys(settings, keys),
        None => Options::from_settings(settings),
    };
    // Applying the options marks every terminal as changed all over, which a new palette,
    // scrollbar or font needs as well.
    if before.as_ref() == Some(&options) && !changes.palette && !changes.scrollbar && !changes.drawn {
        return Vec::new();
    }
    terminal::apply_options(options);
    app.stack().all_terminals().into_iter().map(Effect::Repaint).collect()
}

/// Types `command` and Return into `terminal`, as the user would: the view goes to the end of
/// the history.
///
/// # Errors
/// Why it typed nothing: there is no such terminal, or its keyboard input is locked.
pub fn type_command(app: &App, terminal: TerminalId, command: &str) -> Result<(), String> {
    let state = app
        .stack()
        .terminal_state(terminal)
        .ok_or_else(|| format!("There is no terminal {terminal}."))?;
    if !state.keyboard_input_enabled {
        return Err(format!("The keyboard input of terminal {terminal} is locked."));
    }
    if let Some(backend) = terminal::backend(terminal) {
        // Scripts written for Yakuake expect the command to end with Return.
        backend.write_user_input(format!("{command}\r").into_bytes());
    }
    Ok(())
}
