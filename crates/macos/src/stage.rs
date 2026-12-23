// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The tests with windows. macOS lets only the main thread open those, where no test of Rust runs: so
//! this one is a program of its own, which `cargo test` starts as well. It leaves pictures of what it
//! opens in the folder that `KUDARI_PICTURES` names.

// It is Kudari without its `main`, and without the other tests.
#![allow(dead_code, unused_imports)]

mod bar;
mod bitmap;
mod carry;
mod dialogs;
mod failed;
mod fields;
mod files;
mod fonts;
mod grip;
mod hotkey;
mod keys;
mod language;
mod look;
mod menu;
mod notices;
mod picture;
mod post;
mod print;
mod reader;
mod screens;
mod search;
mod services;
mod settings;
mod testing;
mod tray;
mod view;
mod window;

use std::error::Error;

use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::MainThreadMarker;

fn main() -> Result<(), Box<dyn Error>> {
    // The settings of the user stay as they are.
    let home = std::env::temp_dir().join(format!("kudari-stage-{}", std::process::id()));
    std::fs::create_dir_all(&home)?;
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("HOME", &home) };
    let mtm = MainThreadMarker::new().ok_or("not the main thread")?;
    NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let ended = settings::stage::run(mtm)
        .and_then(|()| dialogs::stage::run(mtm))
        .and_then(|()| failed::stage::run(mtm))
        .and_then(|()| reader::stage::run(mtm))
        .and_then(|()| print::stage::run(mtm));
    std::fs::remove_dir_all(&home)?;
    ended
}
