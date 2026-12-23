// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari on D-Bus: what all desktops have there, the start through the bus, and the way to `KWin`.

// `#[interface]` needs methods with `self`, but all state lives on the Qt thread.
#![allow(clippy::unused_self, clippy::used_underscore_binding)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use zbus::connection::Builder;
use zbus::{Connection, block_on, interface};

use kudari_freedesktop::agents;
#[cfg(feature = "test-hooks")]
use kudari_freedesktop::reply;
use kudari_freedesktop::scripts::{self, SERVICE};

use crate::agent::AGENTS;
#[cfg(feature = "test-hooks")]
use crate::controller::qobject::Controller;
use crate::controller::{Scripting, queue};

const POINTER_SCRIPT_NAME: &str = "kudari-pointer-output";
/// How long to wait for `KWin` before falling back to its active output.
const POINTER_TIMEOUT: Duration = Duration::from_millis(150);
/// Runs inside `KWin`, the only place that knows the pointer position on Wayland.
const POINTER_SCRIPT: &str = r#"callDBus("io.github.marcjose.kudari", "/kudari/pointer", "io.github.marcjose.kudari", "pointerOutput", workspace.screenAt(workspace.cursorPos).name);
"#;

static CONNECTION: OnceLock<Connection> = OnceLock::new();
/// Receiver of the next `pointerOutput` call.
static POINTER_REPLY: Mutex<Option<mpsc::Sender<String>>> = Mutex::new(None);

/// Runs `action` on the Qt thread and waits for the result, or gives `fallback`; see
/// [`kudari_freedesktop::reply::ask`]. Only the test hooks ask on their own; scripts go through
/// [`scripts::Window`].
#[cfg(feature = "test-hooks")]
fn ask<T: Send + 'static>(
    action: impl FnOnce(std::pin::Pin<&mut Controller>) -> T + Send + 'static,
    fallback: T,
) -> impl std::future::Future<Output = T> {
    reply::ask(
        |promise| queue(move |controller| promise.keep(|| action(controller))),
        fallback,
    )
}

/// Brings the calls of scripts to the Qt thread.
#[derive(Clone)]
struct QtThread;

impl scripts::Window for QtThread {
    fn call(&self, call: scripts::Call) {
        queue(move |controller| call(&mut Scripting(controller)));
    }
}

struct Pointer;

#[interface(name = "io.github.marcjose.kudari")]
impl Pointer {
    /// The reply of the `KWin` script started by [`pointer_output`].
    #[zbus(name = "pointerOutput")]
    fn pointer_output(&self, output: String) {
        let sender = POINTER_REPLY.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(sender) = sender {
            let _ = sender.send(output);
        }
    }
}

/// Drives the UI from automated tests; only present with the `test-hooks` feature.
#[cfg(feature = "test-hooks")]
struct TestHooks;

/// See [`TestHooks::settle`]; on a thread of its own, as it waits.
#[cfg(feature = "test-hooks")]
fn settle_within(quiet: Duration, most: Duration) -> bool {
    let started = std::time::Instant::now();
    loop {
        // A trip through the Qt thread: what was queued before has run, and it reads the frames.
        let (sender, receiver) = mpsc::channel();
        queue(move |_| {
            let _ = sender.send(crate::kde::rk_test_quiet_ms());
        });
        let frames = receiver
            .recv_timeout(reply::TIMEOUT)
            .ok()
            .map(|milliseconds| Duration::from_millis(u64::try_from(milliseconds).unwrap_or(0)));
        let calm = [Some(started.elapsed()), frames, kudari_core::stats::quiet()]
            .into_iter()
            .try_fold(Duration::MAX, |least, time| time.map(|time| least.min(time)));
        if calm.is_some_and(|calm| calm >= quiet) {
            return true;
        }
        if started.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(feature = "test-hooks")]
#[interface(name = "io.github.marcjose.kudari.Test")]
impl TestHooks {
    fn key(&self, sequence: String) {
        queue(move |_| crate::kde::rk_test_key(&crate::kde::qs(&sequence)));
    }

    fn input_method(&self, preedit: String, commit: String) {
        queue(move |_| crate::kde::rk_test_input_method(&crate::kde::qs(&preedit), &crate::kde::qs(&commit)));
    }

    /// The counters of what Kudari does, as JSON; see `kudari_core::stats`. They are atomics,
    /// read on this thread without the Qt thread.
    fn stats(&self) -> String {
        kudari_core::stats::json()
    }

    /// Sets the counters back, so that a check counts from now on.
    fn reset_stats(&self) {
        kudari_core::stats::reset();
    }

    /// Whether Kudari has started: its first session is there and, if the settings say so,
    /// its window.
    fn started(&self) -> bool {
        crate::controller::started()
    }

    /// Waits until the user interface has settled: nothing waits for the Qt thread, and
    /// neither a terminal nor a window of Qt Quick has drawn for `quiet` milliseconds since
    /// this call. False when that did not come within `most` milliseconds, at most 20 s.
    async fn settle(&self, quiet: u32, most: u32) -> bool {
        let quiet = Duration::from_millis(quiet.into());
        let most = Duration::from_millis(most.min(20_000).into());
        let reply = reply::Reply::default();
        let answer = reply.clone();
        let waiting = std::thread::Builder::new()
            .name("kudari-settle".to_string())
            .spawn(move || answer.fill(Some(settle_within(quiet, most))));
        if waiting.is_err() {
            return false;
        }
        reply.await.unwrap_or(false)
    }

    /// Paints each terminal that shows anew into `<path>-<terminal>.png`, and again as the
    /// reference, with a text drawn on its own for each cell, into `<path>-reference-…`; and
    /// saves what the window shows in its place into `<path>-<terminal>-shown.png`.
    fn paint_terminals(&self, path: String) {
        queue(move |_| {
            kudari_qt::terminal_item::set_reference_drawing(true);
            kudari_qt::qt::rk_test_paint_terminals(&crate::kde::qs(&format!("{path}-reference")));
            kudari_qt::terminal_item::set_reference_drawing(false);
            kudari_qt::qt::rk_test_paint_terminals(&crate::kde::qs(&path));
        });
    }

    /// Lets each look at the file system for a link wait `milliseconds` first, as at a slow
    /// drive; 0 ends that.
    fn slow_file_looks(&self, milliseconds: u32) {
        kudari_core::file_looks::slow_down(milliseconds.into());
    }

    /// Lets the next `count` programs of new terminals fail to start, and tells how many of
    /// those asked for before were left.
    fn fail_next_starts(&self, count: u32) -> u32 {
        kudari_core::terminal::fail_next_starts(count)
    }

    /// Clicks the visible buttons of QML with this `objectName`, and tells how many.
    async fn click(&self, name: String) -> i32 {
        ask(move |_| crate::kde::rk_test_click(&crate::kde::qs(&name)), 0).await
    }

    /// Where the visible elements with this name are, a line for each: left, top, width and
    /// height in their window, and the title of that window. A button goes by its text as well.
    async fn place(&self, name: String) -> String {
        ask(
            move |_| crate::kde::rk_test_place(&crate::kde::qs(&name)).to_string(),
            String::new(),
        )
        .await
    }

    /// Lets the next frame a terminal paints panic, which breaks only that terminal.
    fn panic_next_paint(&self) {
        kudari_qt::terminal_item::panic_next_paint();
    }

    /// Lets each refresh of a terminal wait `milliseconds` at its end, so that output comes
    /// between a refresh and the paint of its frame; 0 ends that.
    fn slow_refresh(&self, milliseconds: u32) {
        kudari_qt::terminal_item::set_refresh_delay(milliseconds.into());
    }

    /// Lets each frame of a terminal wait `milliseconds` before it reads that, so that output comes
    /// after screen readers heard of the refresh; 0 ends that.
    fn slow_paint(&self, milliseconds: u32) {
        kudari_qt::terminal_item::set_paint_delay(milliseconds.into());
    }

    /// The text of the notification sent last, as it went to `KNotification`.
    fn last_notification(&self) -> String {
        crate::plasma::LAST_NOTIFICATION
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The text under each match of the search that the last frame of the terminal showed,
    /// a line each.
    fn matched_text(&self, terminal: i32) -> String {
        kudari_qt::terminal_item::matched_text(terminal)
    }

    /// Opens `target` as a link of a terminal would after its checks, without them: what the
    /// desktop does with it alone.
    fn open_url(&self, target: String) {
        queue(move |_| kudari_core::services::Desktop::open_url(&crate::plasma::Plasma, &target));
    }

    /// Saves an image of the window, to see what the checks see.
    fn grab(&self, path: String) {
        queue(move |_| crate::kde::rk_test_grab(&crate::kde::qs(&path)));
    }

    /// A property of the objects of QML with this `objectName`, with commas between them.
    async fn property(&self, name: String, property: String) -> String {
        ask(
            move |_| crate::kde::rk_test_property(&crate::kde::qs(&name), &crate::kde::qs(&property)).to_string(),
            String::new(),
        )
        .await
    }

    /// What a screen reader learns of the windows that show: a line for each element with
    /// its role as a number of `QAccessible::Role`, its name and its description, and `focus`
    /// after them for the element with the focus.
    async fn accessible(&self) -> String {
        ask(|_| crate::kde::rk_test_accessible().to_string(), String::new()).await
    }

    /// What a screen reader reads of the terminal with the focus; see
    /// `rk_test_accessible_text` in cpp/kdebridge.cpp.
    async fn accessible_text(&self) -> String {
        ask(|_| crate::kde::rk_test_accessible_text().to_string(), String::new()).await
    }

    /// What the terminals announced to screen readers since the last call; see
    /// `rk_test_accessible_announcements` in cpp/kdebridge.cpp.
    async fn accessible_announcements(&self) -> String {
        ask(
            |_| crate::kde::rk_test_accessible_announcements().to_string(),
            String::new(),
        )
        .await
    }

    /// The length of the text in the clipboard and its first ten characters.
    async fn clipboard(&self) -> String {
        ask(|_| crate::kde::rk_test_clipboard().to_string(), String::new()).await
    }

    async fn state(&self) -> String {
        ask(|_| crate::kde::rk_test_window_state().to_string(), String::new()).await
    }

    /// The subtitle of the tooltip of the tray icon, or "no tray".
    async fn tray_tool_tip(&self) -> String {
        ask(|_| crate::kde::rk_test_tray_tooltip().to_string(), String::new()).await
    }

    /// The background of the terminals, as `#rrggbb`.
    async fn terminal_background(&self) -> String {
        ask(
            |_| {
                let color = kudari_core::colors::active().background;
                format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
            },
            String::new(),
        )
        .await
    }

    fn trigger(&self, action: String) {
        queue(move |c| c.trigger_action(&action, true));
    }

    /// Triggers a checkable action as if it had been switched to `checked`.
    fn toggle(&self, action: String, checked: bool) {
        queue(move |c| c.trigger_action(&action, checked));
    }

    fn menu_value(&self, kind: String, value: i32) {
        queue(move |c| c.menu_value(&kind, value));
    }

    fn save_output(&self, terminal: i32, path: String) {
        queue(move |_| {
            if let Some(backend) = crate::terminal::backend(terminal) {
                let _ = backend.save_output(std::path::Path::new(&path));
            }
        });
    }

    /// Saves the output of a terminal to `path` from now on, as auto save in its menu does
    /// after its dialog; an empty path turns it off.
    fn auto_save(&self, terminal: i32, path: String) {
        queue(move |_| {
            if let Some(backend) = crate::terminal::backend(terminal) {
                *backend.auto_save.lock().unwrap_or_else(PoisonError::into_inner) =
                    (!path.is_empty()).then(|| PathBuf::from(path));
            }
        });
    }

    /// Writes the settings changed meanwhile to the disk now, for checks that read the file.
    async fn flush_settings(&self) -> bool {
        ask(
            |_| {
                crate::kde::rk_config_flush();
                true
            },
            false,
        )
        .await
    }

    fn set_setting(&self, key: String, value: String) {
        queue(move |c| c.set_setting_from_test(&key, &value));
    }

    /// The text of the open question about an AI agent, or nothing.
    async fn agent_question(&self) -> String {
        ask(|_| crate::kde::rk_test_agent_question().to_string(), String::new()).await
    }

    /// Clicks Allow or Deny in the question about an AI agent.
    fn answer_agent(&self, allow: bool) {
        queue(move |_| crate::kde::rk_test_answer_agent(allow));
    }

    /// Whether the window stays below an open dialog of Kudari.
    async fn dialog_open(&self) -> bool {
        ask(|c| *c.dialog_open(), false).await
    }

    /// Whether the bar shows that an AI agent has access.
    async fn agent_access(&self) -> bool {
        ask(|c| *c.agent_access(), false).await
    }

    /// Like a click on the indicator in the bar.
    fn revoke_agents(&self) {
        queue(Controller::revoke_agent_access);
    }

    /// Drops text on the active terminal, as from another program.
    fn drop_text(&self, text: String) {
        queue(move |c| {
            if let Some(terminal) = c.stack().active().map(|session| session.active_terminal) {
                kudari_qt::terminal_item::drop_into(terminal, text, false);
            }
        });
    }

    fn popup(&self, menu: String) {
        queue(move |c| match menu.as_str() {
            "main" => crate::kde::rk_popup_main_menu(1000, 400),
            "session" => {
                let _ = kudari_qt::frontend::frontend().popup_session_menu(40, 370);
            }
            "terminal" => c.test_popup_terminal_menu(),
            drop if drop.starts_with('/') => c.popup_drop_active(drop),
            _ => c.test_popup_tab_menu(),
        });
    }
}

struct Application;

/// Lets `.desktop` activation and `kudari` itself toggle the running window.
#[interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _platform_data: std::collections::HashMap<String, zbus::OwnedVariant>) {
        // Started from the menu, the bus activates Kudari before it has started; that asks
        // for the window, which a toggle after a start that opens it would close again.
        if super::controller::started() {
            queue(super::controller::qobject::Controller::toggle_window);
        } else {
            queue(super::controller::qobject::Controller::show_window);
        }
    }
}

/// The file of the script, written once a run of Kudari, and again where it went: a script of
/// another version can lie there.
fn pointer_script_path() -> Option<PathBuf> {
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    let path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("kudari-pointer-output.js");
    if !WRITTEN.load(Ordering::Relaxed) || !path.exists() {
        std::fs::write(&path, POINTER_SCRIPT).ok()?;
        WRITTEN.store(true, Ordering::Relaxed);
    }
    Some(path)
}

fn unload_pointer_script(connection: &Connection) {
    let _ = block_on(connection.call_method(
        Some("org.kde.KWin"),
        "/Scripting",
        Some("org.kde.kwin.Scripting"),
        "unloadScript",
        &POINTER_SCRIPT_NAME,
    ));
}

/// [`unload_pointer_script`] without waiting for the answer: `KWin` takes the calls of a
/// connection in their order, so the next load comes after it.
fn unload_pointer_script_later(connection: &Connection) {
    let message = zbus::message::Message::method_call("/Scripting", "unloadScript")
        .destination("org.kde.KWin")
        .interface("org.kde.kwin.Scripting")
        .with_flags(zbus::message::Flags::NO_REPLY_EXPECTED)
        .build(&POINTER_SCRIPT_NAME);
    if let Ok(message) = message {
        let _ = block_on(connection.send(&message));
    }
}

/// The output under the mouse pointer.
///
/// `activeOutputName` is no replacement: closing the window hands the focus back to
/// another window, which moves `KWin`'s active output there while the pointer stays put.
/// Blocks for at most [`POINTER_TIMEOUT`] plus two round trips to `KWin`: loading the script
/// and starting it. A script that a Kudari before left is unloaded the first time; after
/// that, each unloads itself, as Kudari tells `KWin` without waiting.
pub fn pointer_output() -> Option<String> {
    static UNLOADED: std::sync::Once = std::sync::Once::new();
    let connection = CONNECTION.get()?;
    let path = pointer_script_path()?;
    UNLOADED.call_once(|| unload_pointer_script(connection));

    let (sender, receiver) = mpsc::channel();
    *POINTER_REPLY.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);

    let script = block_on(connection.call_method(
        Some("org.kde.KWin"),
        "/Scripting",
        Some("org.kde.kwin.Scripting"),
        "loadScript",
        &(path.to_string_lossy().as_ref(), POINTER_SCRIPT_NAME),
    ))
    .ok()?
    .body()
    .deserialize::<i32>()
    .ok()?;
    let script_path = format!("/Scripting/Script{script}");
    let started = block_on(connection.call_method(
        Some("org.kde.KWin"),
        script_path.as_str(),
        Some("org.kde.kwin.Script"),
        "run",
        &(),
    ));
    let output = started.ok().and_then(|_| receiver.recv_timeout(POINTER_TIMEOUT).ok());
    unload_pointer_script_later(connection);
    output
}

/// Owns the service name. Returns `None` when another instance already runs.
pub fn serve() -> zbus::Result<Option<Connection>> {
    let builder = scripts::on(Builder::session(), QtThread)
        .serve_at("/kudari/pointer", Pointer)
        .serve_at(agents::PATH, AGENTS.interface())
        .serve_at("/io/github/marcjose/kudari", Application);
    #[cfg(feature = "test-hooks")]
    let builder = builder.serve_at("/kudari/test", TestHooks);
    let connection = block_on(builder.build())?;
    match block_on(connection.request_name_with_flags(SERVICE, zbus::fdo::RequestNameFlags::DO_NOT_QUEUE)) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner) => {
            let _ = CONNECTION.set(connection.clone());
            AGENTS.watch(connection.clone());
            Ok(Some(connection))
        }
        Ok(_) | Err(zbus::Error::NameTaken) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Toggles the instance that owns the service.
pub fn toggle_running_instance() -> zbus::Result<()> {
    block_on(async {
        let connection = Connection::session().await?;
        connection
            .call_method(
                Some(SERVICE),
                "/kudari/window",
                Some("io.github.marcjose.kudari"),
                "toggleWindowState",
                &(),
            )
            .await?;
        Ok(())
    })
}
