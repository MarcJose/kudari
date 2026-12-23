// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for Windows: the shared Qt parts with pages in the `FluentWinUI3` style, settings
//! in an INI file and the translations of `po/` built in. It builds on Linux as well, where
//! the Win32 parts are missing, so that it can be tried out there.
//!
//! On Windows it is a program without a console, so that starting it opens no console
//! window; the commands of the command line write to the console they came from.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod agents;
mod frontend;
mod win;

use cxx_qt_lib::{QQmlApplicationEngine, QUrl};
use cxx_qt_lib_extras::QApplication;

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

const HELP: &str = "Usage: kudari [OPTION]
       kudari mcp
       kudari call METHOD [ARGUMENT]...

A drop-down terminal. A second start shows or hides the window of the first one.

  mcp          serve the Model Context Protocol on standard input and output, through
               which AI agents use the running Kudari
  call         let a script use the running Kudari; `kudari call --help` lists the methods
  --help       show this help
  --version    show the version";

fn main() {
    // Before anything loads a library, also for `mcp`.
    win::rk_win_harden_dll_search();
    // No one reads the stderr of a program without a console: a panic goes to a file as well.
    kudari_core::panics::install(
        std::env::var_os("LOCALAPPDATA").map(|local| std::path::PathBuf::from(local).join("Kudari").join("panics.log")),
    );
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let command = words.first();
    match command.map(String::as_str) {
        Some("mcp") => {
            win::rk_win_attach_console();
            std::process::exit(agents::run_mcp());
        }
        Some("call") => {
            win::rk_win_attach_console();
            // The user started this one, so the window it opens may take the keyboard.
            win::rk_win_pass_foreground(&cxx_qt_lib::QString::from(&instance_name()));
            std::process::exit(kudari_core::callers::run_script(words.get(1..).unwrap_or_default()));
        }
        Some("--version" | "-v") => {
            win::rk_win_attach_console();
            println!("kudari {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h") => {
            win::rk_win_attach_console();
            println!("{HELP}");
            return;
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    // A second start only toggles the first one: on Windows that needs no Qt, and it ends at
    // once, without building and taking down an application.
    #[cfg(windows)]
    if !win::rk_win_claim_instance(&cxx_qt_lib::QString::from(&instance_name())) {
        std::process::exit(0);
    }
    win::rk_win_prepare_translucency();
    win::rk_win_shorten_frame_queue();
    let mut app = QApplication::new();
    kudari_core::timing::mark("application");
    if let Some(app) = app.as_mut() {
        app.set_application_version(&cxx_qt_lib::QString::from(env!("CARGO_PKG_VERSION")));
    }
    win::rk_win_use_style();
    // As with gettext, LANGUAGE replaces the languages of the system; "en" means none.
    let languages: Vec<String> = match std::env::var("LANGUAGE") {
        Ok(chosen) if !chosen.is_empty() => chosen.split(':').map(str::to_string).collect(),
        _ => kudari_qt::qt::rk_ui_languages()
            .to_string()
            .split(',')
            .map(str::to_string)
            .collect(),
    };
    let language = kudari_core::gettext::install_for(&languages, CATALOGUES);
    win::rk_win_load_qt_texts(&cxx_qt_lib::QString::from(language));
    kudari_qt::frontend::install(&frontend::Windows);
    // Elsewhere, the first one listens on a local socket, which takes the application.
    #[cfg(not(windows))]
    if !win::rk_win_claim_instance(&cxx_qt_lib::QString::from(&instance_name())) {
        return;
    }
    // The first terminal starts without waiting for wsl.exe, and the menus have the
    // distributions by the time they open.
    kudari_core::shells::look_for_wsl();
    kudari_core::timing::mark("bus");
    start_services();
    agents::listen();

    // For checks: `--screenshot=FILE` saves the window as an image and quits.
    if let Some(path) = std::env::args().find_map(|argument| argument.strip_prefix("--screenshot=").map(str::to_string))
    {
        win::rk_win_screenshot_later(&cxx_qt_lib::QString::from(&path), 3000);
    }
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from(
            "qrc:/qt/qml/io/github/marcjose/kudari/windows/qml/Main.qml",
        ));
    }
    kudari_qt::qt::rk_release_when_hidden();
    kudari_core::timing::mark("qml");
    kudari_core::timing::mark("ready");
    let code = app.as_mut().map_or(1, |app| app.exec());
    // The static settings are never dropped, and exit leaves out what dropping would do.
    frontend::flush_settings();
    std::process::exit(code);
}

/// What names this instance for another start: on Windows the name of a mutex in the login
/// session and of a hidden window, elsewhere a socket in the private runtime directory.
fn instance_name() -> String {
    let user: String = kudari_core::process::user()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cfg!(windows) {
        return format!("KudariInstance-{user}");
    }
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| kudari_core::process::home().map(|home| home.join(".cache")))
        .unwrap_or_default();
    directory.join("kudari-windows").to_string_lossy().into_owned()
}

/// The tray icon and the global shortcut, as the settings have them.
fn start_services() {
    use kudari_core::i18n::tr;
    use kudari_core::services::GlobalShortcut;

    let qs = kudari_qt::qt::qs;
    // The text of the menus of KDE, which po/ translates already.
    win::rk_win_setup_tray(&qs(&tr("@action", "Show/Hide Kudari")));
    let settings = kudari_core::settings::Settings::load(kudari_qt::frontend::frontend().store());
    win::rk_win_set_tray_visible(settings.show_systray_icon);
    win::rk_win_watch_theme();
    win::rk_win_keep_altgr();
    let toggle = frontend::Windows.toggle();
    if win::rk_win_register_hotkey(&qs(&toggle)) {
        frontend::show_shortcut_in_tray(&toggle);
    } else {
        eprintln!("kudari: Windows refused the shortcut {toggle}");
        // A program with windows has no console that would show that: the tray tells it.
        let shown = kudari_qt::qt::rk_native_key_sequence(&qs(&toggle)).to_string();
        let text = kudari_core::i18n::tr_arg(
            "@info",
            "Windows does not give Kudari the shortcut %1, which another program may use. Choose another one on the page Shortcuts of the settings.",
            &shown,
        );
        win::rk_win_notify(&qs("Kudari"), &qs(&text), &qs("shortcut"));
    }
}
