// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for KDE Plasma, and for Sway, Hyprland and niri: the program `kudari`. It joins the
//! interface of `kudari-qt` with what comes from KDE Frameworks, D-Bus and the compositor.

mod agent;
mod compositor;
mod config;
mod dbus;
// The test functions of the bridge are only called with the `test-hooks` feature.
#[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
mod kde;
mod look;
mod plasma;

// The modules of the core, under the names the front end has always used for them.
#[cfg(test)]
use kudari_core::fuzz;
use kudari_core::{app, services, settings, start, theme};

// The shared Qt parts, under the names this front end has always used for them.
use kudari_qt::{controller, terminal};

use cxx_qt_lib::{QQmlApplicationEngine, QUrl};
use cxx_qt_lib_extras::QApplication;

/// Whether Kudari only prints something for this option and ends, opening no window. Qt parses
/// the options, once the application exists: see `rk_command_line`.
fn only_prints(argument: &std::ffi::OsStr) -> bool {
    ["-h", "--help", "--help-all", "-v", "--version", "--author", "--license"]
        .iter()
        .any(|option| argument == *option)
}

/// Passes on to the Kudari made for this desktop, with what this one was started with. Gives up if
/// there is none.
fn pass_on() {
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let program = kudari_core::autostart::current_program().ok();
    let Some(other) = program.and_then(|program| start::made_for(&desktops, &program)) else {
        return;
    };
    let mut arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments.is_empty() {
        arguments.push(start::Start::PASSED_ON.into());
    }
    // Comes back only if that fails, and then this one does it.
    let error = std::os::unix::process::CommandExt::exec(std::process::Command::new(&other).args(arguments));
    eprintln!("kudari: {} does not start: {error}", other.display());
}

fn main() {
    // A panic leaves a line with version and place in the journal of the session.
    kudari_core::panics::install(None);
    if !std::env::args_os().skip(1).any(|argument| only_prints(&argument)) {
        pass_on();
    }
    // An AI agent's client starts `kudari mcp`, which talks to the running instance and
    // needs no window of its own.
    if std::env::args_os().nth(1).is_some_and(|argument| argument == "mcp") {
        std::process::exit(kudari_freedesktop::mcp::run(
            kudari_freedesktop::scripts::SERVICE.to_owned(),
        ));
    }
    kudari_core::timing::mark("main");
    if std::env::args_os().skip(1).any(|argument| only_prints(&argument)) {
        // Qt aborts without a display, as over SSH, and what these print needs none.
        // SAFETY: no other thread runs yet that could read the environment.
        unsafe { std::env::set_var("QT_QPA_PLATFORM", "offscreen") };
    }
    let mut app = QApplication::new();
    kudari_core::timing::mark("application");
    kudari_core::i18n::set_translator(kde::tr_arg);
    kudari_core::i18n::set_plain_translator(kde::tr_plain_arg);
    kudari_qt::frontend::install(&plasma::Plasma);
    // Handles --help and --version, which must work next to a running instance.
    kde::rk_command_line(&kde::qs(env!("CARGO_PKG_VERSION")));

    // A second start toggles the running instance.
    let connection = match dbus::serve() {
        Ok(Some(connection)) => Some(connection),
        Ok(None) => {
            if let Err(error) = dbus::toggle_running_instance() {
                eprintln!("kudari: could not reach the running instance: {error}");
                std::process::exit(1);
            }
            return;
        }
        Err(error) => {
            eprintln!("kudari: D-Bus is not available: {error}");
            None
        }
    };

    kudari_core::timing::mark("bus");
    kde::rk_init();
    if let Some(connection) = &connection {
        look::follow(connection);
    }
    kudari_core::stats::report_from_environment();

    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        kde::rk_setup_qml_i18n(engine.as_mut());
        engine.load(&QUrl::from("qrc:/qt/qml/io/github/marcjose/kudari/qml/Main.qml"));
    }
    kudari_qt::qt::rk_release_when_hidden();
    kudari_core::timing::mark("qml");
    let show_tray = settings::Settings::load(&config::KConfig).show_systray_icon;
    kde::rk_finish_startup(show_tray);
    kudari_core::timing::mark("ready");

    let code = app.as_mut().map_or(1, |app| app.exec());
    // Settings changed in the last moments wait for their sync, which an exit would skip.
    kde::rk_config_flush();
    drop(connection);
    // The debug service of QML sends what it recorded as the application goes, and qmlprofiler
    // gets nothing from one that ends without: in the build for it, both go first.
    #[cfg(feature = "qml-profile")]
    {
        drop(engine);
        drop(app);
    }
    std::process::exit(code);
}
