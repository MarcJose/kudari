// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The interface on D-Bus for scripts, which every desktop on Linux has under the same names.
//!
//! The names and the meaning of the methods match Yakuake's `org.kde.yakuake`, so scripts only have to
//! change the service, the interface and the paths of the objects.

pub use kudari_core::scripted::{Call, Window};

use kudari_core::scripted::Value;
use zbus::connection::Builder;
use zbus::fdo;
use zbus::interface;

use crate::reply;

/// The name on the bus, whichever interface runs.
pub const SERVICE: &str = "io.github.marcjose.kudari";

/// Serves the objects for scripts on a connection to the bus.
pub fn on(bus: Builder<'_>, window: impl Window + Clone) -> Builder<'_> {
    bus.serve_at("/kudari/window", Main(Link(window.clone())))
        .serve_at("/kudari/tabs", Tabs(Link(window.clone())))
        .serve_at("/kudari/sessions", Sessions(Link(window)))
}

/// The way to the window. What the methods do there is in [`kudari_core::scripted`].
struct Link<W>(W);

impl<W: Window> Link<W> {
    /// Changes something, without an answer.
    fn tell(&self, method: &'static str, arguments: impl Into<Vec<Value>>) {
        let arguments = arguments.into();
        self.0
            .call(Box::new(move |window| drop(window.call(method, &arguments))));
    }

    /// Calls a method and waits for what it gives; see [`reply::ask`].
    async fn ask(&self, method: &'static str, arguments: impl Into<Vec<Value>>) -> Result<Value, String> {
        let arguments = arguments.into();
        let queue = |promise: reply::Promise<_>| {
            self.0
                .call(Box::new(move |window| promise.keep(|| window.call(method, &arguments))));
        };
        reply::ask(queue, Err("Kudari did not answer in time.".to_string())).await
    }

    async fn number(&self, method: &'static str, arguments: impl Into<Vec<Value>>) -> i32 {
        match self.ask(method, arguments).await {
            Ok(Value::Number(number)) => number,
            _ => -1,
        }
    }

    async fn flag(&self, method: &'static str, arguments: impl Into<Vec<Value>>) -> bool {
        self.ask(method, arguments).await == Ok(Value::Flag(true))
    }

    async fn text(&self, method: &'static str, arguments: impl Into<Vec<Value>>) -> Option<String> {
        match self.ask(method, arguments).await {
            Ok(Value::Text(text)) => Some(text),
            _ => None,
        }
    }
}

/// D-Bus has no negative pixels, and more than any screen has are as good as all of them.
fn length(pixels: u32) -> Value {
    Value::Number(i32::try_from(pixels).unwrap_or(i32::MAX))
}

/// The window itself.
struct Main<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Main<W> {
    #[zbus(name = "toggleWindowState")]
    fn toggle_window_state(&self) {
        self.0.tell("toggleWindowState", []);
    }
}

struct Tabs<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Tabs<W> {
    #[zbus(name = "tabTitle")]
    async fn tab_title(&self, session: i32) -> String {
        self.0.text("tabTitle", [session.into()]).await.unwrap_or_default()
    }

    #[zbus(name = "setTabTitle")]
    fn set_tab_title(&self, session: i32, title: String) {
        self.0.tell("setTabTitle", [session.into(), title.into()]);
    }

    #[zbus(name = "sessionAtTab")]
    async fn session_at_tab(&self, index: i32) -> i32 {
        self.0.number("sessionAtTab", [index.into()]).await
    }
}

struct Sessions<W>(Link<W>);

#[interface(name = "io.github.marcjose.kudari")]
impl<W: Window> Sessions<W> {
    #[zbus(name = "addSession")]
    async fn add_session(&self) -> i32 {
        self.0.number("addSession", []).await
    }

    #[zbus(name = "addSessionTwoHorizontal")]
    async fn add_session_two_horizontal(&self) -> i32 {
        self.0.number("addSessionTwoHorizontal", []).await
    }

    #[zbus(name = "addSessionTwoVertical")]
    async fn add_session_two_vertical(&self) -> i32 {
        self.0.number("addSessionTwoVertical", []).await
    }

    #[zbus(name = "addSessionQuad")]
    async fn add_session_quad(&self) -> i32 {
        self.0.number("addSessionQuad", []).await
    }

    #[zbus(name = "raiseSession")]
    fn raise_session(&self, session: i32) {
        self.0.tell("raiseSession", [session.into()]);
    }

    #[zbus(name = "removeSession")]
    fn remove_session(&self, session: i32) {
        self.0.tell("removeSession", [session.into()]);
    }

    #[zbus(name = "removeTerminal")]
    fn remove_terminal(&self, terminal: i32) {
        self.0.tell("removeTerminal", [terminal.into()]);
    }

    #[zbus(name = "splitSessionAuto")]
    async fn split_session_auto(&self, session: i32) -> i32 {
        self.0.number("splitSessionAuto", [session.into()]).await
    }

    #[zbus(name = "splitSessionLeftRight")]
    async fn split_session_left_right(&self, session: i32) -> i32 {
        self.0.number("splitSessionLeftRight", [session.into()]).await
    }

    #[zbus(name = "splitSessionTopBottom")]
    async fn split_session_top_bottom(&self, session: i32) -> i32 {
        self.0.number("splitSessionTopBottom", [session.into()]).await
    }

    #[zbus(name = "splitTerminalLeftRight")]
    async fn split_terminal_left_right(&self, terminal: i32) -> i32 {
        self.0.number("splitTerminalLeftRight", [terminal.into()]).await
    }

    #[zbus(name = "splitTerminalTopBottom")]
    async fn split_terminal_top_bottom(&self, terminal: i32) -> i32 {
        self.0.number("splitTerminalTopBottom", [terminal.into()]).await
    }

    #[zbus(name = "tryGrowTerminalRight")]
    async fn try_grow_terminal_right(&self, terminal: i32, pixels: u32) -> i32 {
        self.0
            .number("tryGrowTerminalRight", [terminal.into(), length(pixels)])
            .await
    }

    #[zbus(name = "tryGrowTerminalLeft")]
    async fn try_grow_terminal_left(&self, terminal: i32, pixels: u32) -> i32 {
        self.0
            .number("tryGrowTerminalLeft", [terminal.into(), length(pixels)])
            .await
    }

    #[zbus(name = "tryGrowTerminalTop")]
    async fn try_grow_terminal_top(&self, terminal: i32, pixels: u32) -> i32 {
        self.0
            .number("tryGrowTerminalTop", [terminal.into(), length(pixels)])
            .await
    }

    #[zbus(name = "tryGrowTerminalBottom")]
    async fn try_grow_terminal_bottom(&self, terminal: i32, pixels: u32) -> i32 {
        self.0
            .number("tryGrowTerminalBottom", [terminal.into(), length(pixels)])
            .await
    }

    #[zbus(name = "activeSessionId")]
    async fn active_session_id(&self) -> i32 {
        self.0.number("activeSessionId", []).await
    }

    #[zbus(name = "activeTerminalId")]
    async fn active_terminal_id(&self) -> i32 {
        self.0.number("activeTerminalId", []).await
    }

    #[zbus(name = "sessionIdList")]
    async fn session_id_list(&self) -> String {
        self.0.text("sessionIdList", []).await.unwrap_or_default()
    }

    #[zbus(name = "terminalIdList")]
    async fn terminal_id_list(&self) -> String {
        self.0.text("terminalIdList", []).await.unwrap_or_default()
    }

    #[zbus(name = "terminalIdsForSessionId")]
    async fn terminal_ids_for_session_id(&self, session: i32) -> String {
        self.0
            .text("terminalIdsForSessionId", [session.into()])
            .await
            .unwrap_or_else(|| "-1".to_string())
    }

    #[zbus(name = "sessionIdForTerminalId")]
    async fn session_id_for_terminal_id(&self, terminal: i32) -> i32 {
        self.0.number("sessionIdForTerminalId", [terminal.into()]).await
    }

    #[zbus(name = "runCommand")]
    async fn run_command(&self, command: String) -> fdo::Result<()> {
        let ran = self.0.ask("runCommand", [command.into()]).await;
        ran.map(drop).map_err(fdo::Error::AccessDenied)
    }

    #[zbus(name = "runCommandInTerminal")]
    async fn run_command_in_terminal(&self, terminal: i32, command: String) -> fdo::Result<()> {
        let ran = self
            .0
            .ask("runCommandInTerminal", [terminal.into(), command.into()])
            .await;
        ran.map(drop).map_err(fdo::Error::AccessDenied)
    }

    #[zbus(name = "isSessionClosable")]
    async fn is_session_closable(&self, session: i32) -> bool {
        self.0.flag("isSessionClosable", [session.into()]).await
    }

    #[zbus(name = "setSessionClosable")]
    fn set_session_closable(&self, session: i32, closable: bool) {
        self.0.tell("setSessionClosable", [session.into(), closable.into()]);
    }

    #[zbus(name = "hasUnclosableSessions")]
    async fn has_unclosable_sessions(&self) -> bool {
        self.0.flag("hasUnclosableSessions", []).await
    }

    #[zbus(name = "isSessionKeyboardInputEnabled")]
    async fn is_session_keyboard_input_enabled(&self, session: i32) -> bool {
        self.0.flag("isSessionKeyboardInputEnabled", [session.into()]).await
    }

    #[zbus(name = "setSessionKeyboardInputEnabled")]
    fn set_session_keyboard_input_enabled(&self, session: i32, enabled: bool) {
        self.0
            .tell("setSessionKeyboardInputEnabled", [session.into(), enabled.into()]);
    }

    #[zbus(name = "isTerminalKeyboardInputEnabled")]
    async fn is_terminal_keyboard_input_enabled(&self, terminal: i32) -> bool {
        self.0.flag("isTerminalKeyboardInputEnabled", [terminal.into()]).await
    }

    #[zbus(name = "setTerminalKeyboardInputEnabled")]
    fn set_terminal_keyboard_input_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .tell("setTerminalKeyboardInputEnabled", [terminal.into(), enabled.into()]);
    }

    #[zbus(name = "isSessionMonitorActivityEnabled")]
    async fn is_session_monitor_activity_enabled(&self, session: i32) -> bool {
        self.0.flag("isSessionMonitorActivityEnabled", [session.into()]).await
    }

    #[zbus(name = "setSessionMonitorActivityEnabled")]
    fn set_session_monitor_activity_enabled(&self, session: i32, enabled: bool) {
        self.0
            .tell("setSessionMonitorActivityEnabled", [session.into(), enabled.into()]);
    }

    #[zbus(name = "isTerminalMonitorActivityEnabled")]
    async fn is_terminal_monitor_activity_enabled(&self, terminal: i32) -> bool {
        self.0.flag("isTerminalMonitorActivityEnabled", [terminal.into()]).await
    }

    #[zbus(name = "setTerminalMonitorActivityEnabled")]
    fn set_terminal_monitor_activity_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .tell("setTerminalMonitorActivityEnabled", [terminal.into(), enabled.into()]);
    }

    #[zbus(name = "hasTerminalsWithMonitorActivityEnabled")]
    async fn has_terminals_with_monitor_activity_enabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithMonitorActivityEnabled", [session.into()])
            .await
    }

    #[zbus(name = "hasTerminalsWithMonitorActivityDisabled")]
    async fn has_terminals_with_monitor_activity_disabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithMonitorActivityDisabled", [session.into()])
            .await
    }

    #[zbus(name = "isSessionMonitorSilenceEnabled")]
    async fn is_session_monitor_silence_enabled(&self, session: i32) -> bool {
        self.0.flag("isSessionMonitorSilenceEnabled", [session.into()]).await
    }

    #[zbus(name = "setSessionMonitorSilenceEnabled")]
    fn set_session_monitor_silence_enabled(&self, session: i32, enabled: bool) {
        self.0
            .tell("setSessionMonitorSilenceEnabled", [session.into(), enabled.into()]);
    }

    #[zbus(name = "isTerminalMonitorSilenceEnabled")]
    async fn is_terminal_monitor_silence_enabled(&self, terminal: i32) -> bool {
        self.0.flag("isTerminalMonitorSilenceEnabled", [terminal.into()]).await
    }

    #[zbus(name = "setTerminalMonitorSilenceEnabled")]
    fn set_terminal_monitor_silence_enabled(&self, terminal: i32, enabled: bool) {
        self.0
            .tell("setTerminalMonitorSilenceEnabled", [terminal.into(), enabled.into()]);
    }

    #[zbus(name = "hasTerminalsWithMonitorSilenceEnabled")]
    async fn has_terminals_with_monitor_silence_enabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithMonitorSilenceEnabled", [session.into()])
            .await
    }

    #[zbus(name = "hasTerminalsWithMonitorSilenceDisabled")]
    async fn has_terminals_with_monitor_silence_disabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithMonitorSilenceDisabled", [session.into()])
            .await
    }

    #[zbus(name = "hasTerminalsWithKeyboardInputEnabled")]
    async fn has_terminals_with_keyboard_input_enabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithKeyboardInputEnabled", [session.into()])
            .await
    }

    #[zbus(name = "hasTerminalsWithKeyboardInputDisabled")]
    async fn has_terminals_with_keyboard_input_disabled(&self, session: i32) -> bool {
        self.0
            .flag("hasTerminalsWithKeyboardInputDisabled", [session.into()])
            .await
    }
}
