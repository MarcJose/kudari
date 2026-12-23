// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Access to the C++ layer in `cpp/winbridge.cpp`: the global shortcut, the tray icon,
//! notifications and the single instance.

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    unsafe extern "C++" {
        include!("winbridge.h");
        /// Whether this is the only Kudari of the user; otherwise it toggles the other one.
        fn rk_win_claim_instance(name: &QString) -> bool;
        /// Lets the running Kudari bring its window to the front, which this program may do as
        /// the user started it.
        fn rk_win_pass_foreground(name: &QString);
        /// Registers the shortcut that toggles the window from anywhere, in the portable text
        /// of Qt, in place of the one before. False if Windows refused it.
        fn rk_win_register_hotkey(sequence: &QString) -> bool;
        /// Whether Windows has a key for the shortcut `sequence`, with the layout of the
        /// keyboard now.
        fn rk_win_hotkey_supported(sequence: &QString) -> bool;
        fn rk_win_setup_tray(toggle_text: &QString);
        /// The text below the name of Kudari when the pointer rests on the icon in the tray.
        fn rk_win_set_tray_hint(hint: &QString);
        fn rk_win_set_tray_visible(visible: bool);
        /// Tells the user `text`: as a notification of Windows where Kudari runs from its
        /// package, grouped by `event`, else through the icon in the tray.
        fn rk_win_notify(title: &QString, text: &QString, event: &QString);
        /// Whether Windows starts Kudari when the user logs in: 0 no, 1 yes, 2 no, and only
        /// the user can change that, 3 the policy of the organisation decides.
        fn rk_win_autostart() -> i32;
        /// Lets Windows start Kudari at logon, or no longer. False if that failed.
        fn rk_win_set_autostart(enabled: bool) -> bool;
        /// For checks: saves the window as an image after `delay` milliseconds and quits.
        fn rk_win_screenshot_later(path: &QString, delay: i32);
        /// Loads libraries only from the folder of the program and from System32, never from
        /// the working directory or PATH; first thing in main.
        fn rk_win_harden_dll_search();
        /// Writes to the console of the caller, for the commands of the command line: the
        /// program has no console of its own, so that none opens with the window.
        fn rk_win_attach_console();
        /// Gives windows an alpha channel; before the first window exists.
        fn rk_win_prepare_translucency();
        /// One frame waits for the screen instead of two, unless `QT_D3D_MAX_FRAME_LATENCY`
        /// names another number; before the first window exists. The shells do not get it.
        fn rk_win_shorten_frame_queue();
        /// The icon of the windows and the `FluentWinUI3` style, unless `QT_QUICK_CONTROLS_STYLE`
        /// names another; before the QML loads.
        fn rk_win_use_style();
        /// Loads the texts of Qt itself in `language`, named like a catalogue of `po/`: those of
        /// the keys and of its dialogs. They stay English where Qt has none.
        fn rk_win_load_qt_texts(language: &QString);
        /// Light, dark, or as Windows has it: `light`, `dark` or anything else.
        fn rk_win_set_color_scheme(scheme: &QString);
        /// Tells `win_theme_changed` when Windows changes its colors or its scheme.
        fn rk_win_watch_theme();
        /// Has the characters of `AltGr` typed, where a shortcut has the same key with Ctrl+Alt.
        fn rk_win_keep_altgr();
        /// Blurs what shines through the window, or stops it.
        fn rk_win_set_backdrop(blurred: bool);
        /// Whether "Animation effects" is on in the settings of Windows.
        fn rk_win_animations_enabled() -> bool;
    }

    extern "Rust" {
        fn win_hotkey_pressed();
        fn win_tray_activated();
        /// The main menu as JSON, for the icon in the tray; see `kudari_core::menus`.
        fn win_main_menu() -> QString;
        /// The user chose an entry of that menu, given as JSON.
        fn win_menu_chosen(entry: &QString, checked: bool);
        fn win_theme_changed();
    }
}

pub use ffi::*;

/// The global shortcut, the tray icon and another start toggle the window.
fn win_hotkey_pressed() {
    kudari_qt::controller::queue(kudari_qt::controller::qobject::Controller::toggle_window);
}

/// The colors of the window and the terminals follow those of Windows.
fn win_theme_changed() {
    kudari_qt::controller::queue(kudari_qt::controller::qobject::Controller::theme_changed);
}

/// A click on the tray icon, which first took the focus from the window.
fn win_tray_activated() {
    kudari_qt::controller::queue(|controller| controller.trigger_action("tray-activated", false));
}

fn win_main_menu() -> cxx_qt_lib::QString {
    kudari_qt::qt::qs(&crate::frontend::main_menu())
}

/// The window does what its own menu does.
fn win_menu_chosen(entry: &cxx_qt_lib::QString, checked: bool) {
    let entry = entry.to_string();
    kudari_qt::controller::queue(move |controller| controller.menu_chosen(&kudari_qt::qt::qs(&entry), checked));
}
