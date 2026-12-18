// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for Windows with the controls of `WinUI` 3: a draft that no release contains. Only what
//! Windows shows is here; what Kudari does is in `kudari-core`.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod fonts;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod post;
#[cfg(windows)]
mod reader;
#[cfg(windows)]
mod services;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod terminals;
#[cfg(windows)]
mod window;

#[cfg(windows)]
include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

#[cfg(windows)]
fn main() {
    kudari_core::timing::mark("main");
    system::harden();
    if !system::claim(window::toggled) {
        return;
    }
    kudari_core::gettext::install_for(&system::languages(), CATALOGUES);
    kudari_core::shells::look_for_wsl();
    if let Err(error) = windows_reactor::App::run_application::<window::Kudari>(()) {
        system::trouble(&format!("{error:?}"));
    }
    services::flush_settings();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("kudari-winui runs on Windows only");
}
