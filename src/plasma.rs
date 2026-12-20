// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The services of KDE Plasma for the core: the clipboard of Qt, `KNotification`, `KIO`,
//! the color schemes of the global themes, the screens and the strut manager of Plasma,
//! the window effects of `KWin` and `KGlobalAccel`.

use kudari_qt::frontend::{Frontend, Skin};
use kudari_qt::qt;

use crate::app::{Confirm, Question};
use crate::autostart::{self, Autostart};
use crate::compositor::{self, Compositor};
use crate::config::KConfig;
use crate::kde::{self, qs, tr};
use crate::migrate::{self, Paths};
use crate::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, KeyLine, Notifications, Screens, Selection, Startup, Themes,
    Window,
};
use crate::settings::{self, Store};
use crate::theme::Palette;
use kudari_core::i18n::tr_plain;

/// The services of KDE Plasma.
pub struct Plasma;

impl Clipboard for Plasma {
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

impl Notifications for Plasma {
    fn notify(&self, event: &str, text: &str) -> bool {
        #[cfg(feature = "test-hooks")]
        {
            *LAST_NOTIFICATION
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = text.to_string();
        }
        kde::rk_notify(&qs(event), &qs(text));
        true
    }
}

/// The text of the notification Kudari sent last, for the GUI test.
#[cfg(feature = "test-hooks")]
pub static LAST_NOTIFICATION: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

impl Desktop for Plasma {
    fn open_url(&self, url: &str) {
        kde::rk_open_url(&qs(url));
    }

    /// With the search engine of KDE.
    fn web_search(&self, words: &str, _engine: &str) {
        kde::rk_web_search(&qs(words));
    }
}

impl Themes for Plasma {
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        crate::theme::parse_palette(&kde::rk_theme_colors(&qs(theme.unwrap_or_default())).to_string())
    }

    fn installed(&self) -> Vec<(String, String)> {
        let themes: Vec<serde_json::Value> =
            serde_json::from_str(&kde::rk_global_themes_json().to_string()).unwrap_or_default();
        themes
            .iter()
            .filter_map(|theme| {
                Some((
                    theme.get("id")?.as_str()?.to_string(),
                    theme.get("name")?.as_str()?.to_string(),
                ))
            })
            .collect()
    }
}

impl Screens for Plasma {
    fn outputs(&self) -> Vec<String> {
        let names = kde::rk_output_names().to_string();
        names
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn pointer_output(&self) -> Option<String> {
        compositor::running()?.pointer_output()
    }

    fn active_output(&self) -> String {
        compositor::running()
            .and_then(Compositor::active_output)
            .unwrap_or_default()
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let area = compositor::running()?.work_area(output)?;
        Some(in_interface(area, qt::rk_screen_factor(&qs(output))))
    }
}

/// A size in pixels of the desktop in those of the interface, of which each has `factor`.
fn in_interface((width, height): (i32, i32), factor: f64) -> (i32, i32) {
    let pixels = |size: i32| (f64::from(size) / factor) as i32;
    (pixels(width), pixels(height))
}

/// A distance in pixels of the interface in those of the desktop.
fn in_desktop(distance: i32, factor: f64) -> i32 {
    (f64::from(distance) * factor).round() as i32
}

impl Window for Plasma {
    fn slide(&self) {
        kde::rk_slide_window();
    }

    fn place(&self, output: &str, keep_above: bool, left: i32, below: bool) {
        let left = in_desktop(left, qt::rk_screen_factor(&qs(output)));
        let id = compositor::running().and_then(|desktop| desktop.place(output, left));
        if let Some(id) = &id {
            kde::rk_set_window_id(&qs(id));
        }
        kde::rk_place_window(keep_above && id.is_none(), output.is_empty(), left, below);
    }

    fn set_blur(&self, enabled: bool) {
        kde::rk_set_blur(enabled);
    }

    fn set_tray_visible(&self, visible: bool) {
        kde::rk_set_tray_visible(visible);
    }
}

impl GlobalShortcut for Plasma {
    fn toggle(&self) -> String {
        kde::rk_toggle_shortcut().to_string()
    }

    /// KDE asks itself before it takes a shortcut from another program.
    fn set_toggle(&self, sequence: &str) -> bool {
        kde::rk_set_toggle_shortcut(&qs(sequence));
        true
    }

    fn key_line(&self) -> Option<KeyLine> {
        compositor::running()?.key_line(&compositor::Starter::of_kudari())
    }

    /// The shortcut of Yakuake.
    fn foreign_toggle(&self) -> String {
        kde::rk_foreign_toggle_shortcut().to_string()
    }
}

impl Startup for Plasma {
    fn autostart(&self) -> bool {
        Autostart::from_env().is_some_and(|autostart| autostart.enabled())
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        let done = Autostart::from_env()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no folder for the settings"))
            .and_then(|autostart| autostart.set(enabled, &autostart::current_program()?));
        if let Err(error) = &done {
            eprintln!("kudari: the autostart entry could not be changed: {error}");
        }
        done.is_ok()
    }
}

impl Features for Plasma {
    /// Everything but a choice of shells and of light or dark, which are Windows' business.
    /// On another desktop than Plasma, what comes from `KWin` is missing as well; the layer
    /// shell, the tray and the blur exist elsewhere, too.
    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::Shells | Feature::ColorScheme => false,
            Feature::GlobalShortcut | Feature::KeepAbove => kde::rk_is_kwin(),
            // On Plasma, the switch stays while the blur is off in the settings of the desktop.
            Feature::Blur => kde::rk_is_kwin() || kde::rk_can_blur(),
            Feature::Placement => kde::rk_is_kwin() || kde::rk_has_layer_shell(),
            Feature::Tray => kde::rk_is_kwin() || kde::rk_has_tray(),
            Feature::Skins
            | Feature::RemoteCommands
            | Feature::KeyTables
            | Feature::ShortcutDialog
            | Feature::Autostart
            | Feature::PrimarySelection => true,
        }
    }
}

impl Frontend for Plasma {
    fn store(&self) -> &dyn Store {
        &KConfig
    }

    fn set_action_state(&self, name: &str, checked: bool, enabled: bool) {
        kde::rk_set_action_state(&qs(name), checked, enabled);
    }

    fn action_text(&self, name: &str) -> String {
        kde::rk_action_text(&qs(name)).to_string()
    }

    fn shortcuts_json(&self) -> String {
        kde::rk_shortcuts_json().to_string()
    }

    fn reload_shortcuts(&self) {
        kde::rk_reload_shortcuts();
    }

    fn set_menu_state(&self, json: &str) {
        kde::rk_set_menu_state(&qs(json));
    }

    fn highlight_color(&self) -> String {
        kde::rk_highlight_color().to_string()
    }

    fn skins(&self) -> Vec<Skin> {
        let system = Skin {
            id: settings::SYSTEM_SKIN.to_string(),
            name: tr("@item:inlistbox", "System theme"),
            // The list of QML shows it as plain text, which screen readers read.
            description: if kde::rk_is_kwin() {
                tr_plain("@info", "Follows the active Plasma theme.")
            } else {
                tr_plain("@info", "Follows the look of the desktop.")
            },
        };
        let themes = crate::theme::skins(self).into_iter().map(|(id, name)| Skin {
            id,
            name,
            description: tr_plain("@info", "Plasma theme"),
        });
        std::iter::once(system).chain(themes).collect()
    }

    fn popup_main_menu(&self, x: i32, y: i32) -> Option<String> {
        kde::rk_popup_main_menu(x, y);
        None
    }

    fn popup_session_menu(&self, x: i32, y: i32) -> Option<String> {
        kde::rk_popup_session_menu(x, y);
        None
    }

    fn popup_tab_menu(&self, x: i32, y: i32, state: &str) -> Option<String> {
        kde::rk_popup_tab_menu(x, y, &qs(state));
        None
    }

    fn popup_terminal_menu(&self, x: i32, y: i32, can_copy: bool, link: &str, auto_saving: bool) -> Option<String> {
        // The address comes from the program in the terminal: it shows as text, and nothing
        // in it hides or turns around a part of it.
        let shown = kudari_core::view::shown_target(link);
        kde::rk_popup_terminal_menu(x, y, can_copy, &qs(link), &qs(&shown), auto_saving);
        None
    }

    fn popup_drop_menu(&self, x: i32, y: i32, terminal: i32, paths: &str, directory: &str) {
        kde::rk_popup_drop_menu(x, y, terminal, &qs(paths), &qs(directory));
    }

    fn ask(&self, question: &Question) -> bool {
        let kind = match question.confirm {
            Confirm::Quit => kde::Confirm::Quit,
            Confirm::Close => kde::Confirm::Close,
            Confirm::Continue => kde::Confirm::Continue,
        };
        kde::rk_ask_question(
            question.id as i32,
            &qs(&question.text),
            &qs(&question.title),
            kind as i32,
        );
        true
    }

    fn ask_agent(&self, agent: String) {
        crate::agent::ask_user(agent);
    }

    fn close_agent_question(&self) {
        kde::rk_close_agent_question();
    }

    /// KDE changes shortcuts in its own dialog.
    fn set_shortcut(&self, _name: &str, _sequences: &[String]) {}

    fn can_import(&self) -> bool {
        Paths::from_env().and_then(|paths| migrate::read(&paths)).is_some()
    }

    /// Takes over the settings, key tables, color schemes and shortcuts of Yakuake and Konsole.
    fn import(&self) -> bool {
        let Some(paths) = Paths::from_env() else {
            return false;
        };
        let Some(migration) = migrate::read(&paths) else {
            return false;
        };
        if let Err(error) = migration.copy_files(&paths) {
            eprintln!("kudari: could not copy imported files: {error}");
        }
        for (key, value) in &migration.settings {
            settings::store(&KConfig, key, value);
        }
        for (action, sequences) in &migration.shortcuts {
            kde::rk_config_write(&qs("Shortcuts"), &qs(action), &qs(sequences));
        }
        kde::rk_config_flush();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factor_for_the_interface_changes_its_pixels_but_not_the_window() {
        assert_eq!(in_interface((1280, 770), 1.0), (1280, 770));
        assert_eq!(in_interface((1280, 770), 1.25), (1024, 616));
        assert_eq!(
            in_interface((1281, 771), 2.0),
            (640, 385),
            "never wider than the screen"
        );
        assert_eq!(in_desktop(64, 1.0), 64);
        assert_eq!(in_desktop(51, 1.25), 64);
        assert_eq!(in_desktop(0, 2.0), 0);
    }

    #[test]
    fn colors_are_read_in_order_and_checked() {
        let text = "#101010,#202020,#303030,#404040,#505050,#606060,#707070,#808080,#909090,\
                    #a0a0a0,#b0b0b0,#c0c0c0,#d0d0d0,#e0e0e0,#f0f0f0";
        let palette = crate::theme::parse_palette(text).unwrap();
        assert_eq!(palette.header_background, "#101010");
        assert_eq!(palette.highlight, "#505050");
        assert_eq!(palette.inactive, "#f0f0f0");
        assert_eq!(crate::theme::parse_palette("#101010,#202020"), None);
        assert_eq!(crate::theme::parse_palette(""), None);
    }

    #[test]
    fn random_answers_do_no_harm() {
        for input in crate::fuzz::inputs(&["#101010,#202020,#303030,#404040"]) {
            let _ = crate::theme::parse_palette(&input);
            let _ = crate::settings::is_themed(&input);
        }
    }
}
