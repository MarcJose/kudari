// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for GNOME with GTK and the controls of `libadwaita`. Only what GNOME shows is here; what
//! Kudari does is in `kudari-core`.

mod bar;
mod dialogs;
mod finder;
mod fonts;
mod grip;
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
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use kudari_core::start::Start;

use crate::window::Kudari;

/// The name of the program for the desktop, by which it also finds one that runs already.
const ID: &str = "io.github.marcjose.kudari.gnome";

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
            println!("kudari-gnome [{} | {} | mcp | --version]", Start::OPEN, Start::SESSION);
            return glib::ExitCode::SUCCESS;
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    kudari_freedesktop::language::install();
    // One that runs already gets the argument of another start, which ends with that.
    let app = adw::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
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
    let since = Instant::now();
    let started = Rc::new(move |app: &adw::Application, start: &Start| {
        if let Some(kudari) = kudari.get() {
            if start.toggles(since.elapsed()) {
                kudari.toggle();
            }
            return;
        }
        let first = kudari.get_or_init(|| Kudari::new(app));
        if start.opens() {
            first.open();
        }
    });
    let again = started.clone();
    app.connect_command_line(move |app, line| {
        let argument = line
            .arguments()
            .get(1)
            .and_then(|argument| argument.to_str().map(str::to_owned));
        started(app, &Start::new(argument));
        glib::ExitCode::SUCCESS
    });
    // The desktop can also ask for it over D-Bus, without an argument.
    app.connect_activate(move |app| again(app, &Start::new(None)));
    let program = "kudari-gnome";
    let code = app.run_with_args(&[&[program], argument.as_slice()].concat());
    services::flush_settings();
    code
}
