// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Runs the app of an interface in plain Rust: it brings together the app, the programs of the
//! terminals and what an interface has to do for both at the right time, in the right order. The
//! interface fills in a [`Front`] and tells the runner what happens; [`driver`] has the parts.
//!
//! It lives on the thread of the user interface. What the terminals report comes from threads of
//! their own, so the interface brings it there: see [`listen`].

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::app::{App, Effect, Model};
use crate::driver::{self, Terminals};
use crate::input::{prepare_paste, would_execute};
use crate::menus::States;
use crate::process::Signal;
use crate::services::{Clipboard, Selection, Services};
use crate::sessions::{SessionId, SessionType, TerminalId};
use crate::settings::{self, Settings, Store};
use crate::terminal::{self, FrameGate, Report};
use crate::view;

/// What an interface gives the runner besides the services of its platform.
pub trait Front: Services {
    /// Where the settings live.
    fn store(&self) -> &dyn Store;

    /// Whether a window of Kudari has the focus, its menus and dialogs among them.
    fn has_focus(&self) -> bool;

    /// Shows what the runner cannot do itself: everything but [`Effect::Stop`],
    /// [`Effect::RestartSilence`], [`Effect::AutoSave`] and the commands of a terminal that take
    /// no dialog. [`Effect::Notify`] comes only where the platform has no notifications.
    ///
    /// The runner is in use during this call, so the interface notes it and does it afterwards.
    fn show(&self, effect: Effect);
}

/// What comes from the threads of the terminals, for [`Runner::event`].
pub enum Event {
    Report(TerminalId, Report),
    Run(Box<dyn FnOnce() + Send>),
}

struct Listener<P> {
    post: P,
    clipboard: &'static (dyn Clipboard + Sync),
}

impl<P: Fn(Event) + Send + Sync> terminal::Listener for Listener<P> {
    fn run(&self, work: Box<dyn FnOnce() + Send>) {
        (self.post)(Event::Run(work));
    }

    fn report(&self, terminal: TerminalId, report: Report) {
        (self.post)(Event::Report(terminal, report));
    }

    fn clipboard(&self) -> &dyn Clipboard {
        self.clipboard
    }
}

/// Lets the terminals report through `post`, which any thread may call and which brings the event
/// to the thread of the user interface. Once for the process, before the first terminal starts.
pub fn listen(post: impl Fn(Event) + Send + Sync + 'static, clipboard: &'static (dyn Clipboard + Sync)) {
    terminal::set_listener(Box::leak(Box::new(Listener { post, clipboard })));
}

/// Whether the actions of the menus are checked and enabled; one that is not here is not checked,
/// and enabled.
#[derive(Debug, Default)]
pub struct ActionStates(HashMap<&'static str, (bool, bool)>);

impl States for ActionStates {
    fn state(&self, name: &str) -> (bool, bool) {
        self.0.get(name).copied().unwrap_or((false, true))
    }
}

/// How long the output of a terminal waits for a frame that does not come.
const LONGEST_FRAME: Duration = Duration::from_millis(100);

pub struct Runner<F: Front> {
    app: App,
    front: F,
    gate: FrameGate,
    /// The terminals of the tab in front, as the last [`Self::model`] had them.
    visible: Vec<TerminalId>,
    /// Whether a dialog is open, which keeps the window from closing as it loses the focus.
    dialog: bool,
}

impl<F: Front> Runner<F> {
    /// Reads the settings and applies them. Nothing shows before [`Self::start`].
    pub fn new(front: F) -> Self {
        let app = App::new(Settings::load(front.store()));
        let _ = driver::apply_settings(&app, &front);
        front.set_tray_visible(app.settings().show_systray_icon);
        Self {
            app,
            front,
            gate: FrameGate::default(),
            visible: Vec::new(),
            dialog: false,
        }
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    pub fn front(&self) -> &F {
        &self.front
    }

    pub fn settings(&self) -> &Settings {
        self.app.settings()
    }

    /// The tabs and the terminals in front, to show them after an [`Effect::Publish`].
    pub fn model(&mut self) -> Model {
        let model = self.app.model();
        self.visible.clear();
        if let Some((layout, _)) = &model.layout {
            self.visible
                .extend(layout.terminals.iter().map(|(terminal, _)| *terminal));
        }
        model
    }

    fn host(&self) -> Terminals {
        Terminals {
            has_focus: self.front.has_focus(),
        }
    }

    /// Opens the first terminal, and the window if the settings ask for it.
    pub fn start(&mut self) {
        self.update(App::start);
    }

    /// Runs `action` on the app and carries out its effects.
    pub fn update(&mut self, action: impl FnOnce(&mut App) -> Vec<Effect>) {
        let effects = action(&mut self.app);
        self.apply(effects);
    }

    /// Runs an action of the menus and shortcuts.
    pub fn trigger(&mut self, name: &str, checked: bool) {
        let host = self.host();
        let effects = self.app.trigger(name, checked, self.front.store(), &host);
        self.apply(effects);
    }

    /// Takes a value of the menus, of an entry with the type `value`: the width, the height or the
    /// screen of the window, or a signal for the program of the active terminal.
    pub fn choose(&mut self, kind: &str, value: i32) {
        if kind == "signal" {
            let backend = self.app.active_terminal().and_then(terminal::backend);
            if let Some((backend, signal)) = backend.zip(Signal::from_number(value)) {
                backend.send_signal(signal);
            }
            return;
        }
        let effects = self.app.set_window_size(self.front.store(), kind, value);
        self.apply(effects);
    }

    /// The states of the actions for a menu that opens now.
    pub fn action_states(&self) -> ActionStates {
        let backend = self.app.active_terminal().and_then(terminal::backend);
        let of_terminal = |ask: fn(&terminal::Backend) -> bool| backend.as_ref().is_some_and(|backend| ask(backend));
        let saves = |backend: &terminal::Backend| backend.auto_save.lock().is_ok_and(|path| path.is_some());
        let selects = |backend: &terminal::Backend| view::selection_mode(&backend.lock());
        let mut states: HashMap<_, _> = self
            .app
            .session_actions()
            .into_iter()
            .map(|(name, checked, enabled)| (name, (checked, enabled)))
            .collect();
        states.extend([
            ("keep-open", (self.settings().keep_open, true)),
            ("view-full-screen", (self.app.fullscreen(), true)),
            (
                "allow-mouse-tracking",
                (of_terminal(terminal::Backend::tracks_mouse), true),
            ),
            ("auto-save", (of_terminal(saves), true)),
            ("select-mode", (of_terminal(selects), true)),
        ]);
        ActionStates(states)
    }

    /// Opens a tab, with `shell` in place of that of the settings.
    pub fn add_session(&mut self, shell: Option<&str>) -> SessionId {
        let host = self.host();
        let (session, effects) = self.app.add_session_with_shell(SessionType::Single, shell, &host);
        self.apply(effects);
        session
    }

    /// The area for the terminals and the size of a cell, in pixels of the interface.
    pub fn set_geometry(&mut self, width: i32, height: i32, cell_width: f64, cell_height: f64) {
        self.update(|app| app.set_geometry(width, height, cell_width, cell_height));
    }

    /// The shortcut that opens and closes the window, from anywhere.
    pub fn toggle_window(&mut self) {
        let has_focus = self.front.has_focus();
        self.update(|app| app.toggle_window(has_focus));
    }

    /// A click on the icon in the tray.
    pub fn tray_activated(&mut self) {
        let has_focus = self.front.has_focus();
        self.update(|app| app.tray_activated(has_focus, Instant::now()));
    }

    /// The window showed after an [`Effect::WindowVisible`].
    pub fn after_show(&mut self) {
        let (slides, effects) = self.app.after_show();
        if slides {
            self.front.slide();
        }
        self.front.set_blur(self.app.settings().blurs_behind());
        self.apply(effects);
    }

    /// A window of Kudari lost the focus.
    pub fn focus_lost(&mut self) {
        let (has_focus, dialog) = (self.front.has_focus(), self.dialog);
        self.update(|app| app.focus_lost(has_focus, dialog));
    }

    /// A dialog or a menu opened, or the last one closed.
    pub fn set_dialog(&mut self, open: bool) {
        if std::mem::replace(&mut self.dialog, open) && !open {
            self.update(App::dialog_closed);
        }
    }

    /// The answer to an [`Effect::Ask`].
    pub fn answer(&mut self, id: u32, accepted: bool) {
        self.update(|app| app.answer(id, accepted));
        self.set_dialog(false);
    }

    /// Changes a setting, as the pages of the settings show it, and applies it.
    pub fn set_setting(&mut self, key: &str, value: &str) {
        if settings::store(self.front.store(), key, value) {
            self.reload_settings();
        }
    }

    /// Reads the settings again and applies what changed.
    pub fn reload_settings(&mut self) {
        let (_, effects) = driver::reload_settings(&mut self.app, self.front.store(), &self.front);
        self.apply(effects);
    }

    /// The desktop changed its colors.
    pub fn theme_changed(&mut self) {
        let mut effects = driver::apply_settings(&self.app, &self.front);
        effects.push(Effect::PublishSettings);
        self.apply(effects);
    }

    /// What a thread of a terminal sent.
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Run(work) => work(),
            Event::Report(terminal, Report::Output(pending)) => {
                let effects = driver::output(&mut self.app, terminal);
                self.apply(effects);
                self.gate.hold(terminal, pending);
            }
            Event::Report(terminal, Report::Bell(pending)) => {
                drop(pending);
                let has_focus = self.front.has_focus();
                self.update(|app| app.terminal_bell(terminal, has_focus));
            }
            Event::Report(terminal, Report::Exited) => self.update(|app| app.terminal_exited(terminal)),
            Event::Report(terminal, Report::Failed) => self.update(|app| app.terminal_failed(terminal)),
            Event::Report(terminal, Report::Copied(copied)) => {
                let has_focus = self.front.has_focus();
                let effects = driver::copied(&mut self.app, terminal, copied, has_focus, &self.front);
                self.apply(effects);
            }
        }
    }

    /// A frame of a terminal begins: from here on its output is reported again.
    pub fn painted(&mut self, terminal: TerminalId) {
        self.gate.painted(terminal);
    }

    /// Pastes into a terminal, after a question where the text would run as commands at once. A
    /// terminal whose keyboard is locked takes nothing.
    pub fn paste(&mut self, terminal: TerminalId, source: Selection) {
        if !self.app.accepts_keyboard(terminal) {
            return;
        }
        let text = self.front.paste(source);
        let Some(backend) = terminal::backend(terminal).filter(|_| !text.is_empty()) else {
            return;
        };
        let bracketed = backend.bracketed_paste();
        if !bracketed && would_execute(&text) {
            self.update(|app| app.ask_paste(terminal, text));
        } else {
            backend.write_user_input(prepare_paste(&text, bracketed).into_bytes());
        }
    }

    /// Brings titles, badges and monitors up to date. Due after [`Self::poll_interval`], each
    /// time anew.
    pub fn poll(&mut self) {
        self.gate.release(LONGEST_FRAME);
        let effects = driver::poll(&mut self.app);
        self.apply(effects);
    }

    pub fn poll_interval(&self) -> Duration {
        self.app.poll_interval(driver::auto_saves(&self.app))
    }

    /// Carries out `effects` in order, and shows what is left of them.
    fn apply(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let Some(effect) = driver::carry_out(&self.app, effect, &self.front) else {
                continue;
            };
            match &effect {
                Effect::Publish => driver::start_terminals(&mut self.app),
                // Where no frame comes, as for a tab in the background, the next poll lets the
                // output be reported again.
                Effect::Repaint(terminal) if self.app.window_visible() && self.visible.contains(terminal) => {
                    self.gate.asked(*terminal);
                }
                Effect::Ask(_) | Effect::AskAgent(_) => self.dialog = true,
                _ => {}
            }
            self.front.show(effect);
        }
    }
}
