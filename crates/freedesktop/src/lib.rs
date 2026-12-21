// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the desktops on Linux have in common beyond Wayland, for interfaces whose toolkit does not
//! bring it, as KDE's does: the notifications, the icon in the tray and the dialogs for files and
//! printing, all over D-Bus. A thread of its own talks to them, so that a desktop that does not answer holds nothing up.
//!
//! [`agents`] and [`mcp`] are for all of them, KDE as well: the way for AI agents to Kudari.

#![cfg(unix)]
// `#[interface]` needs methods with `self` and all of the arguments of D-Bus.
#![allow(clippy::unused_self, clippy::used_underscore_binding)]

pub mod agents;
mod files;
pub mod language;
pub mod mcp;
mod menu;
pub mod migrate;
mod notifications;
mod portal;
mod print;
mod queue;
pub mod reply;
pub mod scripts;
pub mod settings;
mod tray;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use kudari_core::i18n::tr_arg;
use kudari_core::paper::Paper;
use serde_json::Value;
use zbus::connection::Builder;

use crate::queue::Queue;

/// The program as the desktop shows it.
#[derive(Clone, Debug)]
pub struct Program {
    /// Its name for the desktop, which is also that of its `.desktop` file.
    pub id: &'static str,
    /// Its name for the user.
    pub name: &'static str,
    /// The icons by their names in the theme: that of the program, and the one for the tray.
    pub icon: String,
    pub tray_icon: String,
    /// The bus, if it is not the one of the session.
    pub bus: Option<String>,
}

impl Program {
    fn bus(&self) -> Builder<'static> {
        match &self.bus {
            Some(address) => Builder::address(address.as_str()),
            None => Builder::session(),
        }
        .method_timeout(std::time::Duration::from_secs(5))
    }
}

/// Opens a web address, a file or a folder with the program that the user chose for it.
pub fn open_url(url: &str) {
    let started = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match started {
        // Waits for its end, or it stays as a zombie.
        Ok(mut program) => {
            std::thread::spawn(move || program.wait());
        }
        Err(error) => eprintln!("kudari: xdg-open does not start: {error}"),
    }
}

/// What the user did outside of the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A click on the icon in the tray.
    TrayActivated,
    /// An entry in the menu of the icon, as [`Desktop::set_menu`] got it.
    Picked(Value),
}

/// The connection to the desktop.
pub struct Desktop {
    notifications: Arc<Queue<notifications::Order>>,
    tray: Arc<Queue<tray::Order>>,
    files: Arc<Queue<files::Order>>,
    prints: Arc<Queue<print::Order>>,
}

impl Desktop {
    /// Starts the thread. `on_event` runs on it.
    pub fn new(program: Program, on_event: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let desktop = Self {
            notifications: Arc::default(),
            tray: Arc::default(),
            files: Arc::default(),
            prints: Arc::default(),
        };
        let (notifications, tray) = (desktop.notifications.clone(), desktop.tray.clone());
        let (files, prints) = (desktop.files.clone(), desktop.prints.clone());
        let started = std::thread::Builder::new()
            .name("kudari-desktop".to_owned())
            .spawn(move || {
                let notifications = notifications::run(&program, &notifications);
                let tray = tray::run(&program, &tray, Arc::new(on_event));
                let files = files::run(&program, &files);
                let prints = print::run(&program, &prints);
                zbus::block_on(futures_util::future::join4(notifications, tray, files, prints))
            });
        if let Err(error) = started {
            eprintln!("kudari: no thread for the desktop: {error}");
        }
        desktop
    }

    /// Shows `text`, which is no markup, for one of the events of Kudari, if that is one to show.
    pub fn notify(&self, event: &str, text: &str) {
        if let Some(order) = notifications::Order::new(event, text) {
            self.notifications.put(order);
        }
    }

    /// Takes the notifications away, as the user sees the window.
    pub fn seen(&self) {
        self.notifications.put(notifications::Order::Seen);
    }

    /// Asks for a file to write, beginning with `name` in `folder`. `done` runs on the thread of the
    /// desktop, with nothing if the user chose none.
    pub fn save_file(
        &self,
        title: String,
        name: String,
        folder: Option<PathBuf>,
        done: impl FnOnce(Option<PathBuf>) + Send + 'static,
    ) {
        let done = Box::new(done);
        self.files.put(files::Order {
            title,
            name,
            folder,
            done,
        });
    }

    /// Asks for a printer and prints the PDF that `draw` makes for the paper, on a thread of its own.
    /// `done` runs on the thread of the desktop once the dialog is gone.
    pub fn print(
        &self,
        title: String,
        draw: impl FnOnce(Paper) -> Option<Vec<u8>> + Send + 'static,
        done: impl FnOnce() + Send + 'static,
    ) {
        let (draw, done) = (Box::new(draw), Box::new(done));
        self.prints.put(print::Order { title, draw, done });
    }

    pub fn set_tray_visible(&self, visible: bool) {
        self.tray.put(tray::Order::Visible(visible));
    }

    /// The menu of the icon, as `kudari_core::menus` has them.
    pub fn set_menu(&self, menu: Value) {
        self.tray.put(tray::Order::Menu(menu));
    }

    /// Has the hint of the icon name the shortcut that opens the window, if there is one.
    pub fn set_shortcut(&self, shortcut: &str) {
        let hint = if shortcut.is_empty() {
            String::new()
        } else {
            tr_arg("@info", "<shortcut>%1</shortcut> shows the window", shortcut)
        };
        self.tray.put(tray::Order::Hint(hint));
    }
}
