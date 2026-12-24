// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What an interface offers to scripts, whichever way of the platform they come: over D-Bus on Linux,
//! elsewhere through `kudari call`; see [`crate::callers`].
//!
//! The names and the meaning of the methods match Yakuake's `org.kde.yakuake`.

use std::fmt;

use crate::app::{App, Effect, Monitor};
use crate::driver::{self, Terminals};
use crate::sessions::{Direction, Orientation, Session, SessionType, TerminalState, bounded_title};

/// What a script asks for, for the thread of the window.
pub type Call = Box<dyn FnOnce(&mut dyn Scripted) + Send>;

/// The thread of the window, which gets the calls. It queues them there and returns.
pub trait Window: Send + Sync + 'static {
    /// Hands on the call.
    fn call(&self, call: Call);
}

/// What a method takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Number,
    Flag,
    Text,
}

/// What a method gets, and what it gives back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Nothing,
    Number(i32),
    Flag(bool),
    Text(String),
}

impl fmt::Display for Value {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nothing => Ok(()),
            Self::Number(number) => number.fmt(to),
            Self::Flag(flag) => flag.fmt(to),
            Self::Text(text) => text.fmt(to),
        }
    }
}

impl From<i32> for Value {
    fn from(number: i32) -> Self {
        Self::Number(number)
    }
}

impl From<bool> for Value {
    fn from(flag: bool) -> Self {
        Self::Flag(flag)
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

const SESSION: (&str, Kind) = ("SESSION", Kind::Number);
const TERMINAL: (&str, Kind) = ("TERMINAL", Kind::Number);
const PIXELS: (&str, Kind) = ("PIXELS", Kind::Number);
const ON: (&str, Kind) = ("true|false", Kind::Flag);
const COMMAND: (&str, Kind) = ("COMMAND", Kind::Text);

/// The methods, with what each takes.
pub const METHODS: &[(&str, &[(&str, Kind)])] = &[
    ("toggleWindowState", &[]),
    ("addSession", &[]),
    ("addSessionTwoHorizontal", &[]),
    ("addSessionTwoVertical", &[]),
    ("addSessionQuad", &[]),
    ("raiseSession", &[SESSION]),
    ("removeSession", &[SESSION]),
    ("removeTerminal", &[TERMINAL]),
    ("splitSessionAuto", &[SESSION]),
    ("splitSessionLeftRight", &[SESSION]),
    ("splitSessionTopBottom", &[SESSION]),
    ("splitTerminalLeftRight", &[TERMINAL]),
    ("splitTerminalTopBottom", &[TERMINAL]),
    ("tryGrowTerminalRight", &[TERMINAL, PIXELS]),
    ("tryGrowTerminalLeft", &[TERMINAL, PIXELS]),
    ("tryGrowTerminalTop", &[TERMINAL, PIXELS]),
    ("tryGrowTerminalBottom", &[TERMINAL, PIXELS]),
    ("activeSessionId", &[]),
    ("activeTerminalId", &[]),
    ("sessionIdList", &[]),
    ("terminalIdList", &[]),
    ("terminalIdsForSessionId", &[SESSION]),
    ("sessionIdForTerminalId", &[TERMINAL]),
    ("sessionAtTab", &[("INDEX", Kind::Number)]),
    ("tabTitle", &[SESSION]),
    ("setTabTitle", &[SESSION, ("TITLE", Kind::Text)]),
    ("runCommand", &[COMMAND]),
    ("runCommandInTerminal", &[TERMINAL, COMMAND]),
    ("isSessionClosable", &[SESSION]),
    ("setSessionClosable", &[SESSION, ON]),
    ("hasUnclosableSessions", &[]),
    ("isSessionKeyboardInputEnabled", &[SESSION]),
    ("setSessionKeyboardInputEnabled", &[SESSION, ON]),
    ("isTerminalKeyboardInputEnabled", &[TERMINAL]),
    ("setTerminalKeyboardInputEnabled", &[TERMINAL, ON]),
    ("hasTerminalsWithKeyboardInputEnabled", &[SESSION]),
    ("hasTerminalsWithKeyboardInputDisabled", &[SESSION]),
    ("isSessionMonitorActivityEnabled", &[SESSION]),
    ("setSessionMonitorActivityEnabled", &[SESSION, ON]),
    ("isTerminalMonitorActivityEnabled", &[TERMINAL]),
    ("setTerminalMonitorActivityEnabled", &[TERMINAL, ON]),
    ("hasTerminalsWithMonitorActivityEnabled", &[SESSION]),
    ("hasTerminalsWithMonitorActivityDisabled", &[SESSION]),
    ("isSessionMonitorSilenceEnabled", &[SESSION]),
    ("setSessionMonitorSilenceEnabled", &[SESSION, ON]),
    ("isTerminalMonitorSilenceEnabled", &[TERMINAL]),
    ("setTerminalMonitorSilenceEnabled", &[TERMINAL, ON]),
    ("hasTerminalsWithMonitorSilenceEnabled", &[SESSION]),
    ("hasTerminalsWithMonitorSilenceDisabled", &[SESSION]),
];

/// The methods for the help of the command line, a line for each.
#[must_use]
pub fn list() -> String {
    let line = |(name, takes): &(&str, &[(&str, Kind)])| {
        let words = std::iter::once(*name).chain(takes.iter().map(|(word, _)| *word));
        format!("  {}\n", words.collect::<Vec<_>>().join(" "))
    };
    METHODS.iter().map(line).collect()
}

/// What the words of a command line mean for `method`.
///
/// # Errors
/// A sentence for the script: there is no such method, or it takes something else.
pub fn parse(method: &str, words: &[String]) -> Result<Vec<Value>, String> {
    let (_, takes) = METHODS
        .iter()
        .find(|(name, _)| *name == method)
        .ok_or_else(|| format!("There is no method {method}."))?;
    if takes.len() != words.len() {
        let wanted: Vec<_> = takes.iter().map(|(word, _)| *word).collect();
        return Err(if wanted.is_empty() {
            format!("{method} takes no arguments.")
        } else {
            format!("{method} takes: {}", wanted.join(" "))
        });
    }
    let value = |((name, kind), word): (&(&str, Kind), &String)| match kind {
        Kind::Text => Ok(Value::Text(word.clone())),
        Kind::Number => word
            .parse()
            .map(Value::Number)
            .map_err(|_| format!("{name} is a number, not {word}.")),
        Kind::Flag => word
            .parse()
            .map(Value::Flag)
            .map_err(|_| format!("It is true or false, not {word}.")),
    };
    takes.iter().zip(words).map(value).collect()
}

fn ids(values: impl IntoIterator<Item = i32>) -> Value {
    let values: Vec<_> = values.into_iter().map(|id| id.to_string()).collect();
    Value::Text(values.join(","))
}

/// Resolves `-1` to the active session, which scripts written for Yakuake rely on.
fn resolve(app: &App, session: i32) -> Option<i32> {
    if session == -1 {
        app.stack().active_id()
    } else {
        app.stack().session(session).map(|found| found.id)
    }
}

/// What a terminal can have on or off, and whether it is on; the keyboard is while the terminal takes its
/// input.
type Watched = (Monitor, fn(&TerminalState) -> bool);

/// The mark in the menus says of a keyboard that it is locked.
fn marked(monitor: Monitor, on: bool) -> bool {
    on != (monitor == Monitor::Keyboard)
}

/// The names of the methods for what a terminal can have on or off: `isSessionMonitorSilenceEnabled` has
/// `isSession`, the monitor and `Enabled`.
fn monitor_of(method: &str) -> Option<(&str, Watched, bool)> {
    let (rest, on) = match method.strip_suffix("Enabled") {
        Some(rest) => (rest, true),
        None => (method.strip_suffix("Disabled")?, false),
    };
    let all: [(&str, Watched); 3] = [
        (
            "KeyboardInput",
            (Monitor::Keyboard, |terminal| terminal.keyboard_input_enabled),
        ),
        (
            "MonitorActivity",
            (Monitor::Activity, |terminal| terminal.monitor_activity),
        ),
        (
            "MonitorSilence",
            (Monitor::Silence, |terminal| terminal.monitor_silence),
        ),
    ];
    all.into_iter()
        .find_map(|(name, watched)| Some((rest.strip_suffix(name)?, watched, on)))
}

/// The app of an interface, for a script that changes it.
pub trait Scripted {
    /// The app, to read from.
    fn app(&self) -> &App;

    /// The app, to change. What that returns goes to [`Self::apply`].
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
    /// Calls the method of that name.
    ///
    /// # Errors
    /// A sentence for the script: there is no such method, or why it did nothing.
    pub fn call(&mut self, method: &str, arguments: &[Value]) -> Result<Value, String> {
        use Value::{Flag, Number, Text};

        let split = |window: &mut Self, session, orientation| {
            window
                .change(|app, host| app.split(session, orientation, host))
                .unwrap_or(-1)
                .into()
        };
        // Through the app, so that the new terminal starts where the one split is.
        let split_terminal = |window: &mut Self, terminal, orientation| {
            let split = |app: &mut App, host: &Terminals| app.split_terminal(terminal, Some(orientation), host);
            window.change(split).unwrap_or(-1).into()
        };
        Ok(match (method, arguments) {
            ("toggleWindowState", []) => {
                self.toggle_window();
                Value::Nothing
            }
            ("addSession", []) => self.add(SessionType::Single),
            ("addSessionTwoHorizontal", []) => self.add(SessionType::TwoHorizontal),
            ("addSessionTwoVertical", []) => self.add(SessionType::TwoVertical),
            ("addSessionQuad", []) => self.add(SessionType::Quad),
            ("raiseSession", &[Number(session)]) => self.tell(|app| app.raise(session)),
            ("removeSession", &[Number(session)]) => {
                self.tell(|app| resolve(app, session).map_or_default(|session| app.remove_session(session)))
            }
            ("removeTerminal", &[Number(terminal)]) => self.tell(|app| {
                let target = if terminal == -1 {
                    app.active_terminal()
                } else {
                    Some(terminal)
                };
                let closable = target
                    .and_then(|id| app.stack().session_for_terminal(id))
                    .and_then(|id| app.stack().session(id))
                    .is_some_and(|session| session.closable);
                target
                    .filter(|_| closable)
                    .map_or_default(|target| app.close_terminal(target))
            }),
            ("splitSessionAuto", &[Number(session)]) => split(self, session, None),
            ("splitSessionLeftRight", &[Number(session)]) => split(self, session, Some(Orientation::Horizontal)),
            ("splitSessionTopBottom", &[Number(session)]) => split(self, session, Some(Orientation::Vertical)),
            ("splitTerminalLeftRight", &[Number(terminal)]) => split_terminal(self, terminal, Orientation::Horizontal),
            ("splitTerminalTopBottom", &[Number(terminal)]) => split_terminal(self, terminal, Orientation::Vertical),
            ("tryGrowTerminalRight", &[Number(terminal), Number(by)]) => self.grow(terminal, Direction::Right, by),
            ("tryGrowTerminalLeft", &[Number(terminal), Number(by)]) => self.grow(terminal, Direction::Left, by),
            ("tryGrowTerminalTop", &[Number(terminal), Number(by)]) => self.grow(terminal, Direction::Up, by),
            ("tryGrowTerminalBottom", &[Number(terminal), Number(by)]) => self.grow(terminal, Direction::Down, by),
            ("activeSessionId", []) => self.app().stack().active_id().unwrap_or(-1).into(),
            ("activeTerminalId", []) => self.app().active_terminal().unwrap_or(-1).into(),
            ("sessionIdList", []) => ids(self.app().stack().sessions().map(|session| session.id)),
            ("terminalIdList", []) => ids(self.app().stack().all_terminals()),
            ("terminalIdsForSessionId", &[Number(session)]) => {
                let session = self.app().stack().session(session);
                session.map_or_else(|| ids([-1]), |session| ids(session.terminal_ids()))
            }
            ("sessionIdForTerminalId", &[Number(terminal)]) => {
                self.app().stack().session_for_terminal(terminal).unwrap_or(-1).into()
            }
            ("sessionAtTab", &[Number(index)]) => self.app().stack().session_at_tab(index).into(),
            ("tabTitle", &[Number(session)]) => {
                let title = self.app().stack().tab_title(session);
                title.unwrap_or_default().to_string().into()
            }
            ("setTabTitle", [Number(session), Text(title)]) => self.tell(|app| {
                // Any program of the user can call this, unlike the dialog where the user types.
                app.stack_mut().set_tab_title(*session, &bounded_title(title), true);
                app.refresh()
            }),
            ("runCommand", [Text(command)]) => self.run_command(None, command)?,
            ("runCommandInTerminal", [Number(terminal), Text(command)]) => {
                self.run_command(Some(*terminal), command)?
            }
            ("isSessionClosable", &[Number(session)]) => self.is(session, |session| session.closable),
            ("setSessionClosable", &[Number(session), Flag(closable)]) => self.tell(|app| {
                let session = resolve(app, session).and_then(|id| app.stack_mut().session_mut(id));
                if let Some(session) = session {
                    session.closable = closable;
                }
                app.refresh()
            }),
            ("hasUnclosableSessions", []) => self.app().stack().has_unclosable_sessions().into(),
            _ => self
                .monitor(method, arguments)
                .ok_or_else(|| format!("There is no method {method}."))?,
        })
    }

    /// The methods for the keyboard and the monitors, which are the same for each of them.
    fn monitor(&mut self, method: &str, arguments: &[Value]) -> Option<Value> {
        use Value::{Flag, Number};

        let (what, (monitor, enabled), on) = monitor_of(method)?;
        Some(match (what, on, arguments) {
            ("isSession", true, &[Number(session)]) => {
                self.is(session, |session| session.terminals.values().all(enabled))
            }
            ("isTerminal", true, &[Number(terminal)]) => {
                let state = self.app().stack().terminal_state(terminal);
                state.is_some_and(enabled).into()
            }
            ("hasTerminalsWith", on, &[Number(session)]) => self.is(session, |session| {
                session.terminals.values().any(|terminal| enabled(terminal) == on)
            }),
            ("setSession", true, &[Number(session), Flag(on)]) => self.tell(|app| {
                let session = resolve(app, session);
                session.map_or_default(|session| app.set_all_monitor(session, monitor, marked(monitor, on)))
            }),
            ("setTerminal", true, &[Number(terminal), Flag(on)]) => {
                self.tell(|app| app.terminal_toggled(monitor, terminal, marked(monitor, on)))
            }
            _ => return None,
        })
    }

    fn tell(&mut self, change: impl FnOnce(&mut App) -> Vec<Effect>) -> Value {
        self.update(change);
        Value::Nothing
    }

    /// Whether `read` holds for a session, and not where there is none.
    fn is(&self, session: i32, read: impl FnOnce(&Session) -> bool) -> Value {
        let app = self.app();
        let session = resolve(app, session).and_then(|id| app.stack().session(id));
        session.is_some_and(read).into()
    }

    /// Opens a session, or tells -1 when Kudari has as many as programs may open.
    fn add(&mut self, kind: SessionType) -> Value {
        let add = |app: &mut App, host: &Terminals| {
            if app.has_room_for_session() {
                app.add_session(kind, host)
            } else {
                (-1, Vec::new())
            }
        };
        self.change(add).into()
    }

    fn grow(&mut self, terminal: i32, direction: Direction, pixels: i32) -> Value {
        let grow = |app: &mut App, _: &Terminals| {
            let (width, height) = app.area();
            let grown = app.stack_mut().try_grow(terminal, direction, pixels, width, height);
            (grown, app.refresh())
        };
        self.change(grow).into()
    }

    /// Types `command` into `terminal`, or the active one. That runs code as the user, so it takes a
    /// setting. A script hears why it did not work: no such terminal, or one whose keyboard input the
    /// user locked.
    fn run_command(&mut self, terminal: Option<i32>, command: &str) -> Result<Value, String> {
        let app = self.app();
        if !app.settings().allow_remote_commands {
            return Err("Remote commands are disabled in the settings".to_string());
        }
        let terminal = terminal.or_else(|| app.active_terminal());
        let terminal = terminal.ok_or_else(|| "There is no terminal.".to_string())?;
        driver::type_command(app, terminal, command).map(|()| Value::Nothing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, Store};

    /// The settings before the user changed any.
    struct Defaults;

    impl Store for Defaults {
        fn read(&self, _: &str, _: &str, default: &str) -> String {
            default.to_owned()
        }

        fn write(&self, _: &str, _: &str, _: &str) {}
    }

    struct Bare(App);

    impl Scripted for Bare {
        fn app(&self) -> &App {
            &self.0
        }

        fn app_mut(&mut self) -> &mut App {
            &mut self.0
        }

        fn apply(&mut self, _: Vec<Effect>) {}

        fn has_focus(&self) -> bool {
            true
        }
    }

    fn words(line: &str) -> (String, Vec<String>) {
        let mut words = line.split(' ').map(str::to_owned);
        (words.next().unwrap(), words.collect())
    }

    fn said(window: &mut Bare, line: &str) -> Result<String, String> {
        let (method, words) = words(line);
        let window: &mut dyn Scripted = window;
        window
            .call(&method, &parse(&method, &words)?)
            .map(|value| value.to_string())
    }

    #[test]
    fn every_method_of_the_list_is_there() {
        let mut window = Bare(App::new(Settings::load(&Defaults)));
        for (method, takes) in METHODS {
            let words: Vec<_> = takes
                .iter()
                .map(|(_, kind)| match kind {
                    Kind::Number => "99".to_owned(),
                    Kind::Flag => "true".to_owned(),
                    Kind::Text => "text".to_owned(),
                })
                .collect();
            let window: &mut dyn Scripted = &mut window;
            match window.call(method, &parse(method, &words).unwrap()) {
                Ok(_) => assert!(!method.starts_with("runCommand"), "it takes a setting"),
                Err(refused) => assert!(refused.contains("disabled in the settings"), "{method}: {refused}"),
            }
            assert!(list().contains(method));
        }
    }

    #[test]
    fn words_become_what_a_method_takes() {
        let parsed = |line: &str| {
            let (method, words) = words(line);
            parse(&method, &words)
        };
        assert_eq!(parsed("addSession"), Ok(vec![]));
        assert_eq!(
            parsed("setSessionClosable -1 false"),
            Ok(vec![Value::Number(-1), Value::Flag(false)])
        );
        assert_eq!(
            parsed("setTabTitle 1 7"),
            Ok(vec![Value::Number(1), Value::Text("7".to_owned())])
        );
        for (line, told) in [
            ("dance", "no method dance"),
            ("addSession 1", "takes no arguments"),
            ("raiseSession", "takes: SESSION"),
            ("raiseSession one", "SESSION is a number"),
            ("setSessionClosable 1 yes", "true or false"),
        ] {
            let refused = parsed(line).unwrap_err();
            assert!(refused.contains(told), "{line}: {refused}");
        }
    }

    #[test]
    fn a_script_changes_the_sessions() {
        let mut window = Bare(App::new(Settings::load(&Defaults)));
        let _ = window.0.set_geometry(1000, 800, 10.0, 20.0);
        let window = &mut window;
        assert_eq!(said(window, "activeSessionId").unwrap(), "-1");
        let session = said(window, "addSessionQuad").unwrap();
        assert_eq!(said(window, "sessionIdList").unwrap(), session);
        let terminals = said(window, &format!("terminalIdsForSessionId {session}")).unwrap();
        assert_eq!(terminals.split(',').count(), 4);
        assert_eq!(said(window, "setTabTitle -1 none"), Ok(String::new()));
        assert_eq!(said(window, &format!("setTabTitle {session} build")), Ok(String::new()));
        assert_eq!(said(window, &format!("tabTitle {session}")).unwrap(), "build");
        // A locked keyboard is one that is not enabled.
        assert_eq!(said(window, "isSessionKeyboardInputEnabled -1").unwrap(), "true");
        said(window, "setSessionKeyboardInputEnabled -1 false").unwrap();
        assert_eq!(said(window, "isSessionKeyboardInputEnabled -1").unwrap(), "false");
        assert_eq!(
            said(window, "hasTerminalsWithKeyboardInputDisabled -1").unwrap(),
            "true"
        );
        assert_eq!(
            said(window, "isSessionMonitorSilenceDisabled -1").unwrap_err(),
            "There is no method isSessionMonitorSilenceDisabled."
        );
    }
}
