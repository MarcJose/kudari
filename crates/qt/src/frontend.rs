// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the shared Qt parts ask of the front end they run in: the services of the platform,
//! the storage of the settings, and what only the shell of a front end has, such as its
//! menus, its actions with their shortcuts, its tray icon and its questions.
//!
//! The controller is a `QObject` of cxx-qt and cannot be generic, so the front end installs
//! itself with [`install`] before it loads the QML.

use std::sync::OnceLock;

use kudari_core::pages::{Choice, Surroundings};

use crate::app::Question;
use crate::qt;
use crate::services::{
    Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Services, Startup, Themes, Window,
};
use crate::settings::Store;

/// A choice of the `Skin` setting, as the settings page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skin {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// The terminal that a menu is for.
#[derive(Debug, Default)]
pub struct TerminalMenu {
    /// The link under the pointer, or nothing.
    pub link: String,
    pub can_copy: bool,
    /// The program in it gets the mouse, so that a drag does not select.
    pub mouse_taken: bool,
    pub auto_saving: bool,
}

pub trait Frontend: Services + Send + Sync {
    /// Where the settings live.
    fn store(&self) -> &dyn Store;

    /// Checks or enables an action of the menus and shortcuts, without triggering it.
    fn set_action_state(&self, name: &str, checked: bool, enabled: bool);
    /// The text of an action, without accelerator marks.
    fn action_text(&self, name: &str) -> String;
    /// The shortcuts of the actions, as JSON for the settings.
    fn shortcuts_json(&self) -> String;
    /// Reads the shortcuts again after they were written to the settings.
    fn reload_shortcuts(&self);
    /// The window size and screen as the menu shows them, as JSON.
    fn set_menu_state(&self, json: &str);
    /// The color for highlighting a terminal, as `#rrggbb`.
    fn highlight_color(&self) -> String;
    /// The choices of the `Skin` setting, the theme of the system first.
    fn skins(&self) -> Vec<Skin>;

    // The menus show at `x`, `y` in the window. A front end without menus of its own returns
    // the menu as the data of `kudari_core::menus` instead, which the controller hands to
    // its QML with `menuRequested`.
    fn popup_main_menu(&self, x: i32, y: i32) -> Option<String>;
    fn popup_session_menu(&self, x: i32, y: i32) -> Option<String>;
    /// `state` describes the session and its terminals, as JSON.
    fn popup_tab_menu(&self, x: i32, y: i32, state: &str) -> Option<String>;
    fn popup_terminal_menu(&self, x: i32, y: i32, terminal: &TerminalMenu) -> Option<String>;
    /// Offers what to do with dropped files, and does it; `paths` has one file per line. Returns false
    /// for a front end without a menu of its own, which then shows the one of the core.
    fn popup_drop_menu(&self, x: i32, y: i32, terminal: i32, paths: &str, directory: &str) -> bool;

    /// Asks without blocking; the answer goes to `Controller::answer`. Returns false for a
    /// front end without dialogs of its own, which then asks in its QML.
    fn ask(&self, question: &Question) -> bool;
    /// Asks without blocking whether an AI agent may use Kudari.
    fn ask_agent(&self, agent: String);
    /// Withdraws the question about an agent.
    fn close_agent_question(&self);

    /// Whether settings of another terminal can be taken over.
    fn can_import(&self) -> bool;
    /// Takes them over. Returns false on failure.
    fn import(&self) -> bool;

    /// Gives an action other sequences, for a front end without a shortcut dialog of its own.
    fn set_shortcut(&self, name: &str, sequences: &[String]);
}

static FRONTEND: OnceLock<&'static dyn Frontend> = OnceLock::new();

/// Installs the front end. Only the first call counts.
pub fn install(frontend: &'static dyn Frontend) {
    let _ = FRONTEND.set(frontend);
}

/// The installed front end, or one that does nothing.
pub fn frontend() -> &'static dyn Frontend {
    *FRONTEND.get_or_init(|| &Headless)
}

/// The installed front end, as the pages of the settings ask for it.
pub struct Around;

impl Surroundings for Around {
    fn services(&self) -> &dyn Services {
        frontend()
    }

    fn fonts(&self) -> Vec<String> {
        serde_json::from_str(&qt::rk_fixed_fonts().to_string()).unwrap_or_default()
    }

    fn themes(&self) -> Vec<Choice> {
        let choice = |skin: Skin| Choice {
            value: skin.id,
            text: skin.name,
            description: skin.description,
        };
        frontend().skins().into_iter().map(choice).collect()
    }

    fn shortcuts_text(&self) -> String {
        frontend().action_text("options_configure_keybinding")
    }

    fn can_import(&self) -> bool {
        frontend().can_import()
    }
}

/// Settings that are never stored.
struct Defaults;

impl Store for Defaults {
    fn read(&self, _group: &str, _key: &str, default: &str) -> String {
        default.to_string()
    }

    fn write(&self, _group: &str, _key: &str, _value: &str) {}
}

/// A front end without a platform, before one is installed.
struct Headless;

impl Clipboard for Headless {
    fn copy(&self, _text: &str, _target: Selection) {}

    fn paste(&self, _source: Selection) -> String {
        String::new()
    }
}

impl Desktop for Headless {
    fn open_url(&self, _url: &str) {}
}

impl Notifications for Headless {}
impl Themes for Headless {}
impl Screens for Headless {}
impl Window for Headless {}
impl GlobalShortcut for Headless {}
impl Startup for Headless {}
impl Features for Headless {}

impl Frontend for Headless {
    fn store(&self) -> &dyn Store {
        &Defaults
    }

    fn set_action_state(&self, _name: &str, _checked: bool, _enabled: bool) {}

    fn action_text(&self, _name: &str) -> String {
        String::new()
    }

    fn shortcuts_json(&self) -> String {
        "[]".to_string()
    }

    fn reload_shortcuts(&self) {}

    fn set_menu_state(&self, _json: &str) {}

    fn highlight_color(&self) -> String {
        String::new()
    }

    fn skins(&self) -> Vec<Skin> {
        Vec::new()
    }

    fn popup_main_menu(&self, _x: i32, _y: i32) -> Option<String> {
        None
    }

    fn popup_session_menu(&self, _x: i32, _y: i32) -> Option<String> {
        None
    }

    fn popup_tab_menu(&self, _x: i32, _y: i32, _state: &str) -> Option<String> {
        None
    }

    fn popup_terminal_menu(&self, _x: i32, _y: i32, _terminal: &TerminalMenu) -> Option<String> {
        None
    }

    fn popup_drop_menu(&self, _x: i32, _y: i32, _terminal: i32, _paths: &str, _directory: &str) -> bool {
        false
    }

    fn ask(&self, _question: &Question) -> bool {
        false
    }

    fn ask_agent(&self, _agent: String) {}

    fn close_agent_question(&self) {}

    fn can_import(&self) -> bool {
        false
    }

    fn import(&self) -> bool {
        false
    }

    fn set_shortcut(&self, _name: &str, _sequences: &[String]) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_front_end_nothing_happens() {
        let frontend = frontend();
        assert_eq!(frontend.store().read("Window", "Width", "90"), "90");
        frontend.store().write("Window", "Width", "50");
        assert_eq!(frontend.store().read("Window", "Width", "90"), "90");
        assert!(!frontend.can_import() && !frontend.import());
        assert!(frontend.skins().is_empty());
        assert_eq!(frontend.paste(Selection::Clipboard), "");
        assert_eq!(frontend.work_area("DP-1"), None);
        assert!(frontend.outputs().is_empty() && frontend.pointer_output().is_none());
        assert_eq!(frontend.active_output(), "");
        assert!(frontend.palette(None).is_none() && frontend.installed().is_empty());
        assert_eq!(
            (frontend.toggle(), frontend.foreign_toggle()),
            (String::new(), String::new())
        );
        assert_eq!(frontend.shortcuts_json(), "[]");
        assert_eq!(
            (frontend.action_text("file_quit"), frontend.highlight_color()),
            (String::new(), String::new())
        );
        let question = Question {
            id: 0,
            title: String::new(),
            text: String::new(),
            confirm: crate::app::Confirm::Quit,
        };
        // None of these may fail without a platform.
        frontend.copy("a", Selection::Primary);
        frontend.copy_rich("a", "<b>a</b>");
        assert!(!frontend.notify("bell", "a"));
        frontend.open_url("https://kde.org");
        frontend.web_search("a", "https://example.org/%s");
        frontend.slide();
        frontend.set_blur(true);
        frontend.set_color_scheme("dark");
        frontend.set_toggle("F12");
        frontend.set_action_state("keep-open", true, true);
        frontend.reload_shortcuts();
        frontend.set_menu_state("{}");
        frontend.set_tray_visible(true);
        assert_eq!(frontend.popup_main_menu(0, 0), None);
        assert_eq!(frontend.popup_session_menu(0, 0), None);
        assert_eq!(frontend.popup_tab_menu(0, 0, "{}"), None);
        assert_eq!(frontend.popup_terminal_menu(0, 0, &TerminalMenu::default()), None);
        frontend.popup_drop_menu(0, 0, 0, "/tmp", "/");
        assert!(!frontend.ask(&question));
        frontend.ask_agent("a".into());
        frontend.close_agent_question();
    }
}
