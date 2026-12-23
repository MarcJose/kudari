// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of Windows. Qt answers most of it; the global shortcut goes through
//! `RegisterHotKey`, and notifications through the tray icon. The menus are those of
//! `kudari_core::menus`, which the window shows in its own controls. The backdrop of
//! Windows 11 follows.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use kudari_core::app::Question;
use kudari_core::ini::IniFile;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::settings::{SYSTEM_SKIN, Store};
use kudari_core::theme::Palette;
use kudari_qt::frontend::{Frontend, Skin, TerminalMenu};
use kudari_qt::qt::{self, qs};

use crate::win;

/// The global shortcut without a setting. F12, as on KDE, belongs to the debugger on Windows.
pub const DEFAULT_TOGGLE: &str = "Ctrl+F12";

/// Windows, or another system the program was built for to try it out.
pub struct Windows;

/// `%APPDATA%\Kudari\kudari.ini`, elsewhere `kudari-windows.ini` in the configuration.
fn settings_path() -> PathBuf {
    if let Some(data) = std::env::var_os("APPDATA") {
        return PathBuf::from(data).join("Kudari").join("kudari.ini");
    }
    let configuration = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| kudari_core::process::home().map(|home| home.join(".config")))
        .unwrap_or_default();
    configuration.join("kudari-windows.ini")
}

/// Changes close together, as a slider or the grip of the window sends them, go to the file
/// together this long after the last, as under KDE.
const SAVE_DELAY: Duration = Duration::from_millis(400);

static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| IniFile::open(&settings_path()).with_delay(SAVE_DELAY));

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// What the app last said about its actions, checked and enabled, for the menus.
static ACTIONS: LazyLock<Mutex<HashMap<String, (bool, bool)>>> = LazyLock::new(Mutex::default);

/// The state of the main menu: the width and height of the window.
static MENU: LazyLock<Mutex<serde_json::Value>> = LazyLock::new(Mutex::default);

/// Lets the icon in the tray name the shortcut that opens the window.
pub fn show_shortcut_in_tray(sequence: &str) {
    let shortcut = qt::rk_native_key_sequence(&qs(sequence)).to_string();
    win::rk_win_set_tray_hint(&qs(&kudari_core::shortcuts::tray_hint(&shortcut)));
}

/// The main menu as it is now.
pub fn main_menu() -> String {
    let menu = MENU.lock().unwrap_or_else(PoisonError::into_inner).clone();
    kudari_core::menus::main_menu(&menu, &Recorded).to_string()
}

struct Recorded;

impl kudari_core::menus::States for Recorded {
    /// Actions the app never mentioned are enabled and not checked.
    fn state(&self, name: &str) -> (bool, bool) {
        let actions = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        actions.get(name).copied().unwrap_or((false, true))
    }
}

/// The signals the menu offers: Windows has no others.
const SIGNALS: &[kudari_core::process::Signal] = if cfg!(windows) {
    &[
        kudari_core::process::Signal::Interrupt,
        kudari_core::process::Signal::Terminate,
        kudari_core::process::Signal::Kill,
    ]
} else {
    &kudari_core::menus::SIGNALS
};

impl Clipboard for Windows {
    fn copy(&self, text: &str, target: Selection) {
        qt::rk_clipboard_set(&qs(text), target == Selection::Primary);
    }

    fn copy_rich(&self, text: &str, html: &str) {
        qt::rk_clipboard_set_rich(&qs(text), &qs(html));
    }

    fn paste(&self, source: Selection) -> String {
        qt::rk_clipboard_get(source == Selection::Primary).to_string()
    }
}

impl Notifications for Windows {
    fn notify(&self, event: &str, text: &str) -> bool {
        win::rk_win_notify(&qs("Kudari"), &qs(text), &qs(event));
        true
    }
}

impl Desktop for Windows {
    /// Windows opens files with the program it has for them, which starts programs too, so
    /// whatever comes here passes the check of the core once more.
    fn open_url(&self, url: &str) {
        let schemes = kudari_core::terminal::options().unwrap_or_default().link_schemes;
        if let Some(target) = kudari_core::links::openable(url, &schemes) {
            qt::rk_open_url_with_qt(&qs(&target));
        }
    }
}

impl Themes for Windows {
    /// Windows has one theme, whose colors Qt knows.
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        theme
            .is_none()
            .then(|| kudari_core::theme::parse_palette(&qt::rk_palette_colors().to_string()))
            .flatten()
    }
}

impl Screens for Windows {
    fn outputs(&self) -> Vec<String> {
        let names = qt::rk_screen_names().to_string();
        names
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn pointer_output(&self) -> Option<String> {
        Some(qt::rk_pointer_screen().to_string()).filter(|name| !name.is_empty())
    }

    fn active_output(&self) -> String {
        qt::rk_primary_screen().to_string()
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let size = qt::rk_screen_available_size(&qs(output)).to_string();
        let (width, height) = size.split_once(',')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    }
}

/// The window slides in through its QML.
impl Window for Windows {
    fn animates(&self) -> bool {
        win::rk_win_animations_enabled()
    }

    fn set_blur(&self, enabled: bool) {
        win::rk_win_set_backdrop(enabled);
    }

    fn set_color_scheme(&self, scheme: &str) {
        win::rk_win_set_color_scheme(&qs(scheme));
    }

    fn set_tray_visible(&self, visible: bool) {
        win::rk_win_set_tray_visible(visible);
    }
}

impl GlobalShortcut for Windows {
    fn toggle(&self) -> String {
        SETTINGS.read("Shortcuts", "toggle-window-state", DEFAULT_TOGGLE)
    }

    /// Keeps the shortcut before if Windows refuses the new one, which another program holds.
    fn set_toggle(&self, sequence: &str) -> bool {
        if win::rk_win_register_hotkey(&qs(sequence)) {
            SETTINGS.write("Shortcuts", "toggle-window-state", sequence);
            show_shortcut_in_tray(sequence);
            true
        } else {
            eprintln!("kudari: Windows refused the shortcut {sequence}");
            win::rk_win_register_hotkey(&qs(&self.toggle()));
            false
        }
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        win::rk_win_hotkey_supported(&qs(sequence))
    }
}

impl Startup for Windows {
    fn autostart(&self) -> bool {
        win::rk_win_autostart() == 1
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        win::rk_win_set_autostart(enabled)
    }

    /// The package's startup task, once the user switched it off in Windows, or a policy
    /// fixes it, cannot be switched by Kudari.
    fn autostart_note(&self) -> String {
        match win::rk_win_autostart() {
            2 => kudari_core::i18n::tr(
                "@info",
                "Windows has switched this off for Kudari. You can switch it on again under Settings → Apps → Startup.",
            ),
            3 => kudari_core::i18n::tr(
                "@info",
                "The policy of your organization decides whether Kudari starts when you log in.",
            ),
            _ => String::new(),
        }
    }
}

impl Features for Windows {
    fn supports(&self, feature: Feature) -> bool {
        matches!(
            feature,
            Feature::ShellIntegration
                | Feature::KeyTables
                | Feature::ColorScheme
                | Feature::KeepAbove
                | Feature::Autostart
                | Feature::Tray
                | Feature::Blur
                | Feature::GlobalShortcut
                | Feature::Placement
                | Feature::Renderer
                | Feature::Hinting
        )
    }
}

impl Frontend for Windows {
    fn store(&self) -> &dyn Store {
        &*SETTINGS
    }

    fn set_action_state(&self, name: &str, checked: bool, enabled: bool) {
        let mut actions = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        actions.insert(name.to_string(), (checked, enabled));
    }

    fn action_text(&self, name: &str) -> String {
        kudari_core::menus::action_text(name).unwrap_or_default()
    }

    fn shortcuts_json(&self) -> String {
        kudari_core::actions::shortcuts_json(&*SETTINGS)
    }

    fn reload_shortcuts(&self) {}

    fn set_shortcut(&self, name: &str, sequences: &[String]) {
        kudari_core::actions::set_sequences(&*SETTINGS, name, sequences);
    }

    fn set_menu_state(&self, json: &str) {
        *MENU.lock().unwrap_or_else(PoisonError::into_inner) = serde_json::from_str(json).unwrap_or_default();
    }

    fn highlight_color(&self) -> String {
        self.palette(None).map_or_default(|palette| palette.highlight)
    }

    fn skins(&self) -> Vec<Skin> {
        vec![Skin {
            id: SYSTEM_SKIN.to_string(),
            name: kudari_core::i18n::tr("@item:inlistbox", "System theme"),
            description: String::new(),
        }]
    }

    fn popup_main_menu(&self, _x: i32, _y: i32) -> Option<String> {
        Some(main_menu())
    }

    fn popup_session_menu(&self, _x: i32, _y: i32) -> Option<String> {
        Some(kudari_core::menus::session_menu(kudari_core::shells::installed(), &Recorded).to_string())
    }

    /// The app made the session of the tab the one its actions apply to.
    fn popup_tab_menu(&self, _x: i32, _y: i32, state: &str) -> Option<String> {
        let state: serde_json::Value = serde_json::from_str(state).unwrap_or_default();
        let session = state.get("session").and_then(serde_json::Value::as_i64).unwrap_or(-1);
        let color = state
            .get("color")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        Some(kudari_core::menus::tab_menu_with_color(&Recorded, session, color).to_string())
    }

    fn popup_terminal_menu(&self, _x: i32, _y: i32, terminal: &TerminalMenu) -> Option<String> {
        self.set_action_state("auto-save", terminal.auto_saving, true);
        let terminal = kudari_core::menus::Terminal {
            link: &terminal.link,
            can_copy: terminal.can_copy,
            mouse_taken: terminal.mouse_taken,
            signals: SIGNALS,
        };
        Some(kudari_core::menus::terminal_menu(&terminal, &Recorded).to_string())
    }

    /// The window shows the one of the core.
    fn popup_drop_menu(&self, _x: i32, _y: i32, _terminal: i32, _paths: &str, _directory: &str) -> bool {
        false
    }

    /// The window asks in its QML.
    fn ask(&self, _question: &Question) -> bool {
        false
    }

    fn ask_agent(&self, agent: String) {
        crate::agents::ask_user(agent);
    }

    fn close_agent_question(&self) {
        crate::agents::close_question();
    }

    fn can_import(&self) -> bool {
        false
    }

    fn import(&self) -> bool {
        false
    }
}
