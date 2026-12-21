// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for GNOME with GTK and the controls of `libadwaita`. Only what GNOME shows is here; what
//! Kudari does is in `kudari-core`.

mod bar;
mod dialogs;
mod finder;
mod fonts;
mod keys;
mod later;
mod look;
mod menu;
mod picture;
mod post;
mod print;
mod reader;
mod services;
mod settings;
mod shell;
mod terminals;
mod window;

use std::cell::OnceCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::window::Kudari;

/// The name of the program for the desktop, by which it also finds one that runs already.
const ID: &str = "io.github.marcjose.kudari.gnome";

/// Starts with the window, as from the menu of the programs or with the key.
const OPEN: &str = "open";

/// The terminals draw their background themselves, which may let the desktop through.
/// At the top of the screen, the window has no corners there.
const STYLE: &str = "
window.kudari { background: none; box-shadow: none; }
window.kudari.placed { border-top-left-radius: 0; border-top-right-radius: 0; }
.kudari-bars {
  background: var(--headerbar-bg-color); color: var(--headerbar-fg-color);
  box-shadow: inset 0 1px var(--headerbar-shade-color);
}
.kudari-bars:backdrop { background: var(--headerbar-backdrop-color); }
.kudari-bar { padding: 5px 6px; border-spacing: 3px; }
.kudari-bar tabbar tabbox { padding-top: 0; padding-bottom: 0; }
.kudari-search { padding: 6px; }
";

fn main() -> glib::ExitCode {
    // A panic leaves a line with version and place in the journal of the session.
    kudari_core::panics::install(None);
    let argument = std::env::args_os().nth(1);
    let argument = argument.as_deref().and_then(std::ffi::OsStr::to_str);
    match argument {
        // The client of an AI agent starts it, which talks to the running instance and needs no window.
        Some("mcp") => std::process::exit(kudari_freedesktop::mcp::run(services::agents_name())),
        Some("-v" | "--version") => {
            println!("kudari-gnome {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        Some("-h" | "--help") => {
            println!("kudari-gnome [{OPEN} | mcp | --version]");
            return glib::ExitCode::SUCCESS;
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    kudari_freedesktop::language::install();
    let app = adw::Application::builder().application_id(ID).build();
    app.connect_startup(|app| {
        let style = gtk::CssProvider::new();
        style.load_from_string(&(STYLE.to_owned() + settings::STYLE + &look::style()));
        if let Some(display) = gdk::Display::default() {
            let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            gtk::style_context_add_provider_for_display(&display, &style, priority);
        }
        // Kudari also runs without a window that shows.
        std::mem::forget(app.hold());
    });
    let opens = argument == Some(OPEN);
    let kudari: Rc<OnceCell<Rc<Kudari>>> = Rc::default();
    // The extension calls this for the key.
    let toggle = gio::SimpleAction::new("toggle", None);
    let running = kudari.clone();
    toggle.connect_activate(move |_, _| {
        if let Some(kudari) = running.get() {
            kudari.toggle();
        }
    });
    app.add_action(&toggle);
    app.connect_activate(move |app| {
        // Kudari was started again, which opens or closes the window.
        if let Some(kudari) = kudari.get() {
            kudari.toggle();
            return;
        }
        let first = kudari.get_or_init(|| Kudari::new(app));
        if opens {
            first.open();
        }
    });
    let code = app.run_with_args::<&str>(&[]);
    services::flush_settings();
    code
}
