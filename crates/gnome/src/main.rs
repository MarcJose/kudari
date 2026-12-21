// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for GNOME with GTK and the controls of `libadwaita`. Only what GNOME shows is here; what
//! Kudari does is in `kudari-core`.

mod fonts;
mod keys;
mod picture;
mod post;
mod services;
mod terminals;
mod window;

use std::cell::OnceCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::window::Kudari;

/// The name of the program for the desktop, by which it also finds one that runs already.
const ID: &str = "io.github.marcjose.kudari.gnome";

/// The terminals draw their background themselves, which may let the desktop through.
const STYLE: &str = "window.kudari { background: none; box-shadow: none; }";

fn main() -> glib::ExitCode {
    // A panic leaves a line with version and place in the journal of the session.
    kudari_core::panics::install(None);
    match std::env::args_os().nth(1).as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("-v" | "--version") => {
            println!("kudari-gnome {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        Some("-h" | "--help") => {
            println!("kudari-gnome [--version]");
            return glib::ExitCode::SUCCESS;
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    kudari_freedesktop::language::install();
    let app = adw::Application::builder().application_id(ID).build();
    app.connect_startup(|app| {
        let style = gtk::CssProvider::new();
        style.load_from_string(STYLE);
        if let Some(display) = gdk::Display::default() {
            let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            gtk::style_context_add_provider_for_display(&display, &style, priority);
        }
        // Kudari also runs without a window that shows.
        std::mem::forget(app.hold());
    });
    let kudari: OnceCell<Rc<Kudari>> = OnceCell::new();
    app.connect_activate(move |app| match kudari.get() {
        // Kudari was started again, which opens or closes the window.
        Some(kudari) => kudari.toggle(),
        None => {
            let _ = kudari.set(Kudari::new(app));
        }
    });
    let code = app.run_with_args::<&str>(&[]);
    services::flush_settings();
    code
}
