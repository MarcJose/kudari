// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The interface on D-Bus for scripts, which every desktop on Linux has under the same names.
//!
//! The names and the meaning of the methods match Yakuake's `org.kde.yakuake`, so scripts only have to
//! change the service, the interface and the paths of the objects.

use kudari_core::app::{App, Effect, Monitor};
use kudari_core::driver;
use kudari_core::scripted::Scripted;
use kudari_core::sessions::{Direction, Orientation, Session, SessionType, TerminalState, bounded_title};
use zbus::connection::Builder;
use zbus::fdo;
use zbus::interface;

use crate::reply;

/// The name on the bus, whichever interface runs.
pub const SERVICE: &str = "io.github.marcjose.kudari";

/// What a script asks for, for the thread of the window.
pub type Call = Box<dyn FnOnce(&mut dyn Scripted) + Send>;

/// The thread of the window, which gets the calls. It queues them there and returns.
pub trait Window: Send + Sync + 'static {
    fn call(&self, call: Call);
}

/// Serves the objects for scripts on a connection to the bus.
pub fn on(bus: Builder<'_>, window: impl Window + Clone) -> Builder<'_> {
    bus.serve_at("/kudari/window", Main(Link(window.clone())))
        .serve_at("/kudari/tabs", Tabs(Link(window.clone())))
        .serve_at("/kudari/sessions", Sessions(Link(window)))
}

fn ids(values: impl IntoIterator<Item = i32>) -> String {
    let values: Vec<_> = values.into_iter().map(|id| id.to_string()).collect();
    values.join(",")
}

/// Resolves `-1` to the active session, which scripts written for Yakuake rely on.
fn resolve(app: &App, session: i32) -> Option<i32> {
    if session == -1 {
        app.stack().active_id()
    } else {
        app.stack().session(session).map(|found| found.id)
    }
}

fn all_terminals(session: &Session, test: impl Fn(&TerminalState) -> bool) -> bool {
    session.terminals.values().all(test)
}

fn any_terminal(session: &Session, test: impl Fn(&TerminalState) -> bool) -> bool {
    session.terminals.values().any(test)
}

/// The way to the window, with what several methods do there.
struct Link<W>(W);

impl<W: Window> Link<W> {
    /// Changes something, without an answer.
    fn update(&self, change: impl FnOnce(&mut App) -> Vec<Effect> + Send + 'static) {
        self.0.call(Box::new(|window| window.update(change)));
    }

    /// Changes something and waits for what came of it, or gives `fallback`; see [`reply::ask`].
    async fn change<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut App, &driver::Terminals) -> (T, Vec<Effect>) + Send + 'static,
        fallback: T,
    ) -> T {
        let queue = |promise: reply::Promise<T>| {
            self.0.call(Box::new(|window| promise.keep(|| window.change(change))));
        };
        reply::ask(queue, fallback).await
    }

    /// Reads something.
    async fn ask<T: Send + 'static>(&self, read: impl FnOnce(&App) -> T + Send + 'static, fallback: T) -> T {
        self.change(|app, _| (read(app), Vec::new()), fallback).await
    }

    /// Types `command` into `terminal`, or the active one. That runs code as the user, so it takes a
    /// setting. A script hears why it did not work: no such terminal, or one whose keyboard input the
    /// user locked.
    async fn run_command(&self, terminal: Option<i32>, command: String) -> fdo::Result<()> {
        let run = move |app: &App| {
            if !app.settings().allow_remote_commands {
                return Err("Remote commands are disabled in the settings".to_string());
            }
            let terminal = terminal.or_else(|| app.active_terminal());
            let terminal = terminal.ok_or_else(|| "There is no terminal.".to_string())?;
            driver::type_command(app, terminal, &command)
        };
        let late = Err("Kudari did not answer in time.".to_string());
        self.ask(run, late).await.map_err(fdo::Error::AccessDenied)
    }

    /// Opens a session, or tells -1 when Kudari has as many as programs may open.
    async fn add(&self, kind: SessionType) -> i32 {
        let add = move |app: &mut App, host: &driver::Terminals| {
            if app.has_room_for_session() {
                app.add_session(kind, host)
            } else {
                (-1, Vec::new())
            }
        };
        self.change(add, -1).await
    }

    async fn split(&self, session: i32, orientation: Option<Orientation>) -> i32 {
        let split = move |app: &mut App, host: &driver::Terminals| app.split(session, orientation, host);
        self.change(split, None).await.unwrap_or(-1)
    }

    /// Splits through the app, so that the new terminal starts where the one split is.
    async fn split_terminal(&self, terminal: i32, orientation: Orientation) -> i32 {
        let split =
            move |app: &mut App, host: &driver::Terminals| app.split_terminal(terminal, Some(orientation), host);
        self.change(split, None).await.unwrap_or(-1)
    }

    async fn grow(&self, terminal: i32, direction: Direction, pixels: u32) -> i32 {
        let grow = move |app: &mut App, _: &driver::Terminals| {
            let (width, height) = app.area();
            let stack = app.stack_mut();
            let grown = stack.try_grow(terminal, direction, pixels as i32, width, height);
            (grown, app.refresh())
        };
        self.change(grow, -1).await
    }

    async fn session_flag(&self, session: i32, read: impl FnOnce(&Session) -> bool + Send + 'static) -> bool {
        let flag = move |app: &App| {
            resolve(app, session)
                .and_then(|id| app.stack().session(id))
                .is_some_and(read)
        };
        self.ask(flag, false).await
    }

    async fn terminal_flag(&self, terminal: i32, read: impl FnOnce(&TerminalState) -> bool + Send + 'static) -> bool {
        let flag = move |app: &App| app.stack().terminal_state(terminal).is_some_and(read);
        self.ask(flag, false).await
    }

    fn set_session_flag(&self, session: i32, monitor: Monitor, checked: bool) {
        self.update(move |app| {
            resolve(app, session).map_or_default(|session| app.set_all_monitor(session, monitor, checked))
        });
    }
}

/// The window itself.
struct Main<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Main<W> {
    #[zbus(name = "toggleWindowState")]
    fn toggle_window_state(&self) {
        self.0.0.call(Box::new(|window| window.toggle_window()));
    }
}

struct Tabs<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Tabs<W> {
    #[zbus(name = "tabTitle")]
    async fn tab_title(&self, session: i32) -> String {
        self.0
            .ask(
                move |app| app.stack().tab_title(session).unwrap_or_default().to_string(),
                String::new(),
            )
            .await
    }

    #[zbus(name = "setTabTitle")]
    fn set_tab_title(&self, session: i32, title: String) {
        self.0.update(move |app| {
            // Any program on the bus can call this, unlike the dialog where the user types.
            app.stack_mut().set_tab_title(session, &bounded_title(&title), true);
            app.refresh()
        });
    }

    #[zbus(name = "sessionAtTab")]
    async fn session_at_tab(&self, index: i32) -> i32 {
        self.0.ask(move |app| app.stack().session_at_tab(index), -1).await
    }
}

struct Sessions<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Sessions<W> {
    #[zbus(name = "addSession")]
    async fn add_session(&self) -> i32 {
        self.0.add(SessionType::Single).await
    }

    #[zbus(name = "addSessionTwoHorizontal")]
    async fn add_session_two_horizontal(&self) -> i32 {
        self.0.add(SessionType::TwoHorizontal).await
    }

    #[zbus(name = "addSessionTwoVertical")]
    async fn add_session_two_vertical(&self) -> i32 {
        self.0.add(SessionType::TwoVertical).await
    }

    #[zbus(name = "addSessionQuad")]
    async fn add_session_quad(&self) -> i32 {
        self.0.add(SessionType::Quad).await
    }

    #[zbus(name = "raiseSession")]
    fn raise_session(&self, session: i32) {
        self.0.update(move |app| app.raise(session));
    }

    #[zbus(name = "removeSession")]
    fn remove_session(&self, session: i32) {
        self.0
            .update(move |app| resolve(app, session).map_or_default(|session| app.remove_session(session)));
    }

    #[zbus(name = "removeTerminal")]
    fn remove_terminal(&self, terminal: i32) {
        self.0.update(move |app| {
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
        });
    }

    #[zbus(name = "splitSessionAuto")]
    async fn split_session_auto(&self, session: i32) -> i32 {
        self.0.split(session, None).await
    }

    #[zbus(name = "splitSessionLeftRight")]
    async fn split_session_left_right(&self, session: i32) -> i32 {
        self.0.split(session, Some(Orientation::Horizontal)).await
    }

    #[zbus(name = "splitSessionTopBottom")]
    async fn split_session_top_bottom(&self, session: i32) -> i32 {
        self.0.split(session, Some(Orientation::Vertical)).await
    }

    #[zbus(name = "splitTerminalLeftRight")]
    async fn split_terminal_left_right(&self, terminal: i32) -> i32 {
        self.0.split_terminal(terminal, Orientation::Horizontal).await
    }

    #[zbus(name = "splitTerminalTopBottom")]
    async fn split_terminal_top_bottom(&self, terminal: i32) -> i32 {
        self.0.split_terminal(terminal, Orientation::Vertical).await
    }

    #[zbus(name = "tryGrowTerminalRight")]
    async fn try_grow_terminal_right(&self, terminal: i32, pixels: u32) -> i32 {
        self.0.grow(terminal, Direction::Right, pixels).await
    }

    #[zbus(name = "tryGrowTerminalLeft")]
    async fn try_grow_terminal_left(&self, terminal: i32, pixels: u32) -> i32 {
        self.0.grow(terminal, Direction::Left, pixels).await
    }

    #[zbus(name = "tryGrowTerminalTop")]
    async fn try_grow_terminal_top(&self, terminal: i32, pixels: u32) -> i32 {
        self.0.grow(terminal, Direction::Up, pixels).await
    }

    #[zbus(name = "tryGrowTerminalBottom")]
    async fn try_grow_terminal_bottom(&self, terminal: i32, pixels: u32) -> i32 {
        self.0.grow(terminal, Direction::Down, pixels).await
    }

    #[zbus(name = "activeSessionId")]
    async fn active_session_id(&self) -> i32 {
        self.0.ask(|app| app.stack().active_id().unwrap_or(-1), -1).await
    }

    #[zbus(name = "activeTerminalId")]
    async fn active_terminal_id(&self) -> i32 {
        self.0.ask(|app| app.active_terminal().unwrap_or(-1), -1).await
    }

    #[zbus(name = "sessionIdList")]
    async fn session_id_list(&self) -> String {
        self.0
            .ask(
                |app| ids(app.stack().sessions().map(|session| session.id)),
                String::new(),
            )
            .await
    }

    #[zbus(name = "terminalIdList")]
    async fn terminal_id_list(&self) -> String {
        self.0.ask(|app| ids(app.stack().all_terminals()), String::new()).await
    }

    #[zbus(name = "terminalIdsForSessionId")]
    async fn terminal_ids_for_session_id(&self, session: i32) -> String {
        self.0
            .ask(
                move |app| {
                    let session = app.stack().session(session);
                    session.map_or_else(|| "-1".to_string(), |session| ids(session.terminal_ids()))
                },
                "-1".to_string(),
            )
            .await
    }

    #[zbus(name = "sessionIdForTerminalId")]
    async fn session_id_for_terminal_id(&self, terminal: i32) -> i32 {
        self.0
            .ask(move |app| app.stack().session_for_terminal(terminal).unwrap_or(-1), -1)
            .await
    }

    #[zbus(name = "runCommand")]
    async fn run_command(&self, command: String) -> zbus::fdo::Result<()> {
        self.0.run_command(None, command).await
    }

    #[zbus(name = "runCommandInTerminal")]
    async fn run_command_in_terminal(&self, terminal: i32, command: String) -> zbus::fdo::Result<()> {
        self.0.run_command(Some(terminal), command).await
    }

    #[zbus(name = "isSessionClosable")]
    async fn is_session_closable(&self, session: i32) -> bool {
        self.0.session_flag(session, |s| s.closable).await
    }

    #[zbus(name = "setSessionClosable")]
    fn set_session_closable(&self, session: i32, closable: bool) {
        self.0.update(move |app| {
            let session = resolve(app, session).and_then(|id| app.stack_mut().session_mut(id));
            if let Some(session) = session {
                session.closable = closable;
            }
            app.refresh()
        });
    }

    #[zbus(name = "hasUnclosableSessions")]
    async fn has_unclosable_sessions(&self) -> bool {
        self.0.ask(|app| app.stack().has_unclosable_sessions(), false).await
    }

    #[zbus(name = "isSessionKeyboardInputEnabled")]
    async fn is_session_keyboard_input_enabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| all_terminals(s, |t| t.keyboard_input_enabled))
            .await
    }

    #[zbus(name = "setSessionKeyboardInputEnabled")]
    fn set_session_keyboard_input_enabled(&self, session: i32, enabled: bool) {
        self.0.set_session_flag(session, Monitor::Keyboard, !enabled);
    }

    #[zbus(name = "isTerminalKeyboardInputEnabled")]
    async fn is_terminal_keyboard_input_enabled(&self, terminal: i32) -> bool {
        self.0.terminal_flag(terminal, |t| t.keyboard_input_enabled).await
    }

    #[zbus(name = "setTerminalKeyboardInputEnabled")]
    fn set_terminal_keyboard_input_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .update(move |app| app.terminal_toggled(Monitor::Keyboard, terminal, !enabled));
    }

    #[zbus(name = "isSessionMonitorActivityEnabled")]
    async fn is_session_monitor_activity_enabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| all_terminals(s, |t| t.monitor_activity))
            .await
    }

    #[zbus(name = "setSessionMonitorActivityEnabled")]
    fn set_session_monitor_activity_enabled(&self, session: i32, enabled: bool) {
        self.0.set_session_flag(session, Monitor::Activity, enabled);
    }

    #[zbus(name = "isTerminalMonitorActivityEnabled")]
    async fn is_terminal_monitor_activity_enabled(&self, terminal: i32) -> bool {
        self.0.terminal_flag(terminal, |t| t.monitor_activity).await
    }

    #[zbus(name = "setTerminalMonitorActivityEnabled")]
    fn set_terminal_monitor_activity_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .update(move |app| app.terminal_toggled(Monitor::Activity, terminal, enabled));
    }

    #[zbus(name = "hasTerminalsWithMonitorActivityEnabled")]
    async fn has_terminals_with_monitor_activity_enabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| any_terminal(s, |t| t.monitor_activity))
            .await
    }

    #[zbus(name = "hasTerminalsWithMonitorActivityDisabled")]
    async fn has_terminals_with_monitor_activity_disabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| any_terminal(s, |t| !t.monitor_activity))
            .await
    }

    #[zbus(name = "isSessionMonitorSilenceEnabled")]
    async fn is_session_monitor_silence_enabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| all_terminals(s, |t| t.monitor_silence))
            .await
    }

    #[zbus(name = "setSessionMonitorSilenceEnabled")]
    fn set_session_monitor_silence_enabled(&self, session: i32, enabled: bool) {
        self.0.set_session_flag(session, Monitor::Silence, enabled);
    }

    #[zbus(name = "isTerminalMonitorSilenceEnabled")]
    async fn is_terminal_monitor_silence_enabled(&self, terminal: i32) -> bool {
        self.0.terminal_flag(terminal, |t| t.monitor_silence).await
    }

    #[zbus(name = "setTerminalMonitorSilenceEnabled")]
    fn set_terminal_monitor_silence_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .update(move |app| app.terminal_toggled(Monitor::Silence, terminal, enabled));
    }

    #[zbus(name = "hasTerminalsWithMonitorSilenceEnabled")]
    async fn has_terminals_with_monitor_silence_enabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| any_terminal(s, |t| t.monitor_silence))
            .await
    }

    #[zbus(name = "hasTerminalsWithMonitorSilenceDisabled")]
    async fn has_terminals_with_monitor_silence_disabled(&self, session: i32) -> bool {
        self.0
            .session_flag(session, |s| any_terminal(s, |t| !t.monitor_silence))
            .await
    }

    #[zbus(name = "hasTerminalsWithKeyboardInputEnabled")]
    async fn has_terminals_with_keyboard_input_enabled(&self, session: i32) -> bool {
        self.0.session_flag(session, Session::has_keyboard_input_enabled).await
    }

    #[zbus(name = "hasTerminalsWithKeyboardInputDisabled")]
    async fn has_terminals_with_keyboard_input_disabled(&self, session: i32) -> bool {
        self.0.session_flag(session, Session::has_keyboard_input_disabled).await
    }
}
