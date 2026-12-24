// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for Windows with the controls of `WinUI` 3: a draft that no release contains. Only what
//! Windows shows is here; what Kudari does is in `kudari-core`.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod drag;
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
mod notices;
#[cfg(windows)]
mod post;
#[cfg(windows)]
mod print;
#[cfg(windows)]
mod reader;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod services;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod slide;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod terminals;
#[cfg(windows)]
mod window;

#[cfg(windows)]
include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

#[cfg(windows)]
const HELP: &str = "Usage: kudari-winui [OPTION]
       kudari-winui mcp
       kudari-winui call METHOD [ARGUMENT]...

A drop-down terminal. A second start shows or hides the window of the first one.

  mcp          serve the Model Context Protocol on standard input and output, through
               which AI agents use the running Kudari
  call         let a script use the running Kudari; `kudari-winui call --help` lists the methods
  --help       show this help
  --version    show the version";

/// Does what the words of the command line ask for, and gives the code to end with. None where they
/// ask for the window.
#[cfg(windows)]
fn command(words: &[String]) -> Option<i32> {
    let (first, rest) = words.split_first()?;
    let (help, version) = (
        matches!(first.as_str(), "--help" | "-h"),
        matches!(first.as_str(), "--version" | "-v"),
    );
    if !help && !version && !matches!(first.as_str(), "mcp" | "call") {
        return None;
    }
    system::attach_console();
    Some(match first.as_str() {
        // In English, as everything an agent hears.
        "mcp" => kudari_core::callers::run_mcp("Kudari is not running. The user can start it from the Start menu."),
        "call" => {
            // The user started this one, so the window it opens may take the keyboard.
            system::pass_foreground();
            kudari_core::callers::run_script(rest)
        }
        _ if help => {
            println!("{HELP}");
            0
        }
        _ => {
            println!("kudari-winui {}", env!("CARGO_PKG_VERSION"));
            0
        }
    })
}

#[cfg(windows)]
fn main() {
    kudari_core::timing::mark("main");
    system::harden();
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    if let Some(code) = command(&words) {
        std::process::exit(code);
    }
    if !system::claim(window::toggled) {
        return;
    }
    kudari_core::gettext::install_for(&system::languages(), CATALOGUES);
    kudari_core::shells::look_for_wsl();
    services::AGENTS.listen();
    if let Err(error) = windows_reactor::App::run_application::<window::Kudari>(()) {
        system::trouble(&format!("{error:?}"));
    }
    services::flush_settings();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("kudari-winui runs on Windows only");
}
