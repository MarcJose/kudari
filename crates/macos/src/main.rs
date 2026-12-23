// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for macOS with AppKit. Only what macOS shows is here; what Kudari does is in `kudari-core`.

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
#[cfg(test)]
mod testing;
mod tray;
mod view;
mod window;

use std::path::Path;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationTerminateReply};
use objc2_foundation::{MainThreadMarker, NSNotification};

use crate::window::Kudari;

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            Kudari::start(self.mtm());
        }

        /// Another start of Kudari.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _: &NSApplication, _: bool) -> bool {
            Kudari::reopen();
            false
        }

        /// A screen came or went, or the Dock moved.
        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn did_change_screen_parameters(&self, _: &NSNotification) {
            Kudari::screens_changed();
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            Kudari::ends();
            NSApplicationTerminateReply::TerminateNow
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

/// The Finder starts programs in `/`, where no terminal should begin.
fn from_home() {
    if std::env::current_dir().is_ok_and(|here| here == Path::new("/"))
        && let Some(home) = std::env::home_dir()
    {
        let _ = std::env::set_current_dir(home);
    }
}

fn main() {
    // A panic leaves a line with version and place in the log of the system.
    kudari_core::panics::install(None);
    let argument = std::env::args_os().nth(1);
    match argument.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("-v" | "--version") => {
            println!("kudari-macos {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("-h" | "--help") => {
            println!("kudari-macos [--version | mcp | call METHOD [ARGUMENT]...]");
            return;
        }
        // The client of an AI agent starts it, which talks to the running instance and needs no window.
        // In English, as everything an agent hears.
        Some("mcp") => std::process::exit(kudari_core::callers::run_mcp(
            "Kudari is not running. The user can open it from the Applications folder.",
        )),
        // A script uses the running instance.
        Some("call") => {
            let words: Vec<_> = std::env::args_os().skip(2).collect();
            let words: Vec<_> = words.iter().map(|word| word.to_string_lossy().into_owned()).collect();
            std::process::exit(kudari_core::callers::run_script(&words));
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    language::install();
    language::export();
    from_home();
    let app = NSApplication::sharedApplication(mtm);
    // No icon in the Dock and no menu bar of its own, as the drop-down terminals of others: the
    // icon of Kudari is in the menu bar.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
