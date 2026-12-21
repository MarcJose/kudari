// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of GNOME, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use kudari_core::agent::Request;
use kudari_core::app::Effect;
use kudari_core::autostart;
use kudari_core::fonts;
use kudari_core::ini::IniFile;
use kudari_core::options::Options;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Front;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::start::Start;
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;
use kudari_freedesktop::agents::{self, Agents, Answer};
use kudari_freedesktop::reply::Promise;
use kudari_freedesktop::settings;
use kudari_freedesktop::{Desktop as Linux, Program};
use kudari_freedesktop::{migrate, scripts};

use crate::fonts::{Choice, GnomeFonts};
use crate::keys;
use crate::look::Look;
use crate::picture::Picture;
use crate::post::{self, Mail};
use crate::shell::Shell;

/// The settings of this interface.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| settings::open("kudari-gnome"));

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// The clipboard for the threads of the terminals: only that of the window may use the one of GTK.
pub struct Board;

pub static BOARD: Board = Board;

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        post::send(Mail::Copy(target, text.to_owned(), None));
    }

    fn copy_rich(&self, text: &str, html: &str) {
        post::send(Mail::Copy(Selection::Clipboard, text.to_owned(), Some(html.to_owned())));
    }

    /// Nothing: it comes through [`Front::asks_to_paste`].
    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

/// The clipboard of GNOME, or what is selected.
fn board(target: Selection) -> Option<gdk::Clipboard> {
    let display = gdk::Display::default()?;
    Some(match target {
        Selection::Clipboard => display.clipboard(),
        Selection::Primary => display.primary_clipboard(),
    })
}

/// Brings a text to the clipboard, with its colors for programs that take them.
pub fn copy(target: Selection, text: &str, html: Option<&str>) {
    let Some(board) = board(target) else {
        return;
    };
    let Some(html) = html else {
        board.set_text(text);
        return;
    };
    let html = gdk::ContentProvider::for_bytes("text/html", &glib::Bytes::from(html.as_bytes()));
    let plain = gdk::ContentProvider::for_value(&text.to_value());
    let both = gdk::ContentProvider::new_union(&[html, plain]);
    if board.set_content(Some(&both)).is_err() {
        board.set_text(text);
    }
}

/// GNOME. What it has to show waits until the window does it.
pub struct Gnome {
    pub effects: RefCell<Vec<Effect>>,
    /// The window has the keyboard.
    pub focus: Cell<bool>,
    pub look: Look,
    pub shell: Shell,
    /// There is a tray, which GNOME has only by an extension of others. Ubuntu comes with one.
    tray: Rc<Cell<bool>>,
}

impl Gnome {
    pub fn new(look: Look, shell: Shell) -> Self {
        let tray = Rc::new(Cell::new(false));
        let (comes, goes) = (tray.clone(), tray.clone());
        // Until Kudari ends.
        gio::bus_watch_name(
            gio::BusType::Session,
            "org.kde.StatusNotifierWatcher",
            gio::BusNameWatcherFlags::NONE,
            move |_, _, _| comes.set(true),
            move |_, _| goes.set(false),
        );
        Self {
            effects: RefCell::default(),
            focus: Cell::default(),
            look,
            shell,
            tray,
        }
    }
}

impl Front for Gnome {
    fn store(&self) -> &dyn Store {
        &*SETTINGS
    }

    fn has_focus(&self) -> bool {
        self.focus.get()
    }

    fn show(&self, effect: Effect) {
        self.effects.borrow_mut().push(effect);
    }

    fn asks_to_paste(&self, terminal: TerminalId, source: Selection) -> bool {
        if let Some(board) = board(source) {
            board.read_text_async(gio::Cancellable::NONE, move |text| {
                if let Ok(Some(text)) = text {
                    post::send(Mail::Paste(terminal, text.into()));
                }
            });
        }
        true
    }

    fn can_import(&self) -> bool {
        migrate::is_possible()
    }

    fn import(&self) -> bool {
        migrate::run(&*SETTINGS)
    }
}

impl Toolkit for Gnome {
    type Choice = Choice;
    type Fonts = GnomeFonts;
    type Sheet = Picture;

    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Choice {
        Choice::new(settings, options, zoom, self.look.fixed(), self.look.texts())
    }

    fn fonts(&self, choice: &Choice) -> GnomeFonts {
        GnomeFonts::new(choice)
    }

    fn cell(&self, choice: &Choice, spacing: i32, ratio: f64) -> fonts::Cell {
        choice.cell(spacing, ratio)
    }

    fn text_size(&self, choice: &Choice, text: &str) -> (f64, f64) {
        choice.text_size(text)
    }

    fn hint_files(&self) -> impl FnOnce(TerminalId, HintFiles) + Send + 'static {
        |terminal, files| post::send(Mail::HintFiles(terminal, files))
    }
}

impl Clipboard for Gnome {
    fn copy(&self, text: &str, target: Selection) {
        copy(target, text, None);
    }

    fn copy_rich(&self, text: &str, html: &str) {
        copy(Selection::Clipboard, text, Some(html));
    }

    fn paste(&self, source: Selection) -> String {
        BOARD.paste(source)
    }
}

impl Desktop for Gnome {
    fn open_url(&self, url: &str) {
        kudari_freedesktop::open_url(url);
    }
}

impl Themes for Gnome {
    /// The colors that windows of GNOME have now.
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        theme.is_none().then(|| self.look.palette())
    }
}

/// The screens, each with its name.
pub fn screens() -> Vec<(String, gdk::Monitor)> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    let monitors = display.monitors();
    let monitors = monitors.iter::<gdk::Monitor>().filter_map(Result::ok);
    monitors
        .filter_map(|monitor| Some((monitor.connector()?.into(), monitor)))
        .collect()
}

impl Screens for Gnome {
    fn outputs(&self) -> Vec<String> {
        screens().into_iter().map(|(name, _)| name).collect()
    }

    fn pointer_output(&self) -> Option<String> {
        self.shell.current()
    }

    /// The first one: which one is in use, GNOME tells no program.
    fn active_output(&self) -> String {
        self.outputs().into_iter().next().unwrap_or_default()
    }

    /// All of the screen without the extension: how high the top bar is, GNOME tells no program.
    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        if let Some((_, _, width, height)) = self.shell.area(output) {
            return Some((width, height));
        }
        let (_, monitor) = screens().into_iter().find(|(name, _)| name == output)?;
        let place = monitor.geometry();
        Some((place.width(), place.height()))
    }
}

impl Features for Gnome {
    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::PrimarySelection | Feature::Autostart | Feature::RemoteCommands | Feature::KeyTables => true,
            Feature::Tray => self.tray.get(),
            Feature::Placement | Feature::KeepAbove | Feature::GlobalShortcut => self.shell.is_there(),
            _ => false,
        }
    }
}

impl GlobalShortcut for Gnome {
    fn toggle(&self) -> String {
        let key = self.shell.key().and_then(|key| keys::sequence(&key));
        key.unwrap_or_default()
    }

    fn set_toggle(&self, sequence: &str) -> bool {
        let key = if sequence.is_empty() {
            Some(String::new())
        } else {
            keys::accelerator(sequence)
        };
        key.is_some_and(|key| self.shell.set_key(&key))
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        keys::accelerator(sequence).is_some()
    }

    fn foreign_toggle(&self) -> String {
        migrate::yakuake_shortcut()
    }
}

/// The autostart entry. Other desktops have an interface of their own.
const ENTRY: autostart::Entry = autostart::Entry {
    id: crate::ID,
    argument: Some(Start::SESSION),
    desktop: Some("GNOME"),
};

impl Startup for Gnome {
    fn autostart(&self) -> bool {
        autostart::is_on(ENTRY)
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        autostart::switch(ENTRY, enabled)
    }
}

/// The extension places the window, which GTK draws without help.
impl Window for Gnome {
    fn set_tray_visible(&self, visible: bool) {
        if visible {
            DESKTOP.set_shortcut(&self.toggle());
        }
        DESKTOP.set_tray_visible(visible);
    }
}

/// Kudari as the desktop shows it.
fn program() -> Program {
    Program {
        id: crate::ID,
        name: "Kudari",
        icon: crate::ID.to_owned(),
        tray_icon: format!("{}-symbolic", crate::ID),
        bus: None,
    }
}

/// The notifications and the tray.
pub static DESKTOP: LazyLock<Linux> = LazyLock::new(|| Linux::new(program(), |event| post::send(Mail::Desktop(event))));

impl Notifications for Gnome {
    fn notify(&self, event: &str, text: &str) -> bool {
        DESKTOP.notify(event, text);
        true
    }
}

/// Passes on what AI agents and scripts ask for.
#[derive(Clone)]
pub struct Mailing;

impl scripts::Window for Mailing {
    fn call(&self, call: scripts::Call) {
        post::send(Mail::Script(call));
    }
}

impl agents::Window for Mailing {
    fn request(&self, agent: Option<String>, request: Request, promise: Promise<Answer>) {
        post::send(Mail::Agent(agent, request, promise));
    }

    fn gone(&self, agent: String) {
        post::send(Mail::Left(agent));
    }
}

/// Where [`AGENTS`] is on the bus.
pub fn agents_name() -> String {
    agents::name(crate::ID)
}

/// The way for AI agents and scripts to this window.
pub static AGENTS: LazyLock<Arc<Agents<Mailing>>> = LazyLock::new(|| {
    let agents = Agents::new(Mailing);
    agents.serve(&program());
    agents
});

#[cfg(test)]
mod tests {
    /// GNOME colors only the areas of such an icon, and knows a picture by how its file begins.
    #[test]
    fn a_tray_can_show_the_icons() {
        let large = include_str!("../../../data/icons/io.github.marcjose.kudari.svg");
        let small = include_str!("../../../data/icons/io.github.marcjose.kudari-symbolic.svg");
        for icon in [large, small] {
            assert!(icon.find("<svg").unwrap() < 256);
        }
        assert!(!small.contains("stroke"));
    }
}
