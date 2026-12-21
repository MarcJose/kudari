// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the smallest interface brings: a place for the settings, a clipboard and a font. The rest
//! is the fallback of the core.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};

use kudari_core::app::Effect;
use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign};
use kudari_core::fonts::{Face, Piece, Source};
use kudari_core::runner::Front;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::Store;

/// The clipboard and the primary selection.
pub struct Board(Mutex<[String; 2]>);

pub static BOARD: Board = Board(Mutex::new([String::new(), String::new()]));

impl Board {
    fn text<R>(&self, target: Selection, action: impl FnOnce(&mut String) -> R) -> R {
        let [clipboard, primary] = &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        action(match target {
            Selection::Clipboard => clipboard,
            Selection::Primary => primary,
        })
    }
}

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        self.text(target, |place| text.clone_into(place));
    }

    fn paste(&self, source: Selection) -> String {
        self.text(source, |place| place.clone())
    }
}

/// The settings, by their keys alone.
#[derive(Default)]
pub struct Table(pub RefCell<HashMap<String, String>>);

impl Store for Table {
    fn read(&self, _: &str, key: &str, default: &str) -> String {
        self.0.borrow().get(key).cloned().unwrap_or_else(|| default.to_owned())
    }

    fn write(&self, _: &str, key: &str, value: &str) {
        self.0.borrow_mut().insert(key.to_owned(), value.to_owned());
    }
}

/// The interface: it notes what it has to show.
#[derive(Default)]
pub struct Smallest {
    pub store: Table,
    pub focus: Cell<bool>,
    pub tray: Cell<bool>,
    /// The desktop has a primary selection.
    pub primary: Cell<bool>,
    pub shown: RefCell<VecDeque<Effect>>,
    /// The texts of the notifications among them, which stay.
    pub told: RefCell<Vec<String>>,
    /// The toolkit gives what is copied only later, to the terminals that asked for it.
    pub late: Cell<bool>,
    pub asked: RefCell<Vec<(TerminalId, Selection)>>,
    /// The shortcut from anywhere, where the desktop has one. It takes only `F12` and `F11`, and
    /// another program has `F11`.
    pub toggle: RefCell<Option<String>>,
    /// The shortcut of Yakuake.
    pub foreign: RefCell<String>,
    /// The width that Yakuake left, for an import.
    pub yakuake: Cell<Option<u32>>,
    /// Whether Kudari starts with the session, where the desktop can do that.
    pub autostart: Cell<Option<bool>>,
}

impl Front for Smallest {
    fn store(&self) -> &dyn Store {
        &self.store
    }

    fn has_focus(&self) -> bool {
        self.focus.get()
    }

    fn show(&self, effect: Effect) {
        if let Effect::Notify { text, .. } = &effect {
            self.told.borrow_mut().push(text.clone());
        }
        self.shown.borrow_mut().push_back(effect);
    }

    fn asks_to_paste(&self, terminal: TerminalId, source: Selection) -> bool {
        if self.late.get() {
            self.asked.borrow_mut().push((terminal, source));
        }
        self.late.get()
    }

    fn can_import(&self) -> bool {
        self.yakuake.get().is_some()
    }

    fn import(&self) -> bool {
        if let Some(width) = self.yakuake.get() {
            self.store.write("Window", "Width", &width.to_string());
        }
        self.can_import()
    }
}

impl Clipboard for Smallest {
    fn copy(&self, text: &str, target: Selection) {
        BOARD.copy(text, target);
    }

    fn paste(&self, source: Selection) -> String {
        BOARD.paste(source)
    }
}

impl Window for Smallest {
    fn set_tray_visible(&self, visible: bool) {
        self.tray.set(visible);
    }
}

impl Features for Smallest {
    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::PrimarySelection => self.primary.get(),
            Feature::GlobalShortcut => self.toggle.borrow().is_some(),
            Feature::Autostart => self.autostart.get().is_some(),
            _ => false,
        }
    }
}

impl Desktop for Smallest {
    fn open_url(&self, _: &str) {}
}

impl GlobalShortcut for Smallest {
    fn toggle(&self) -> String {
        self.toggle.borrow().clone().unwrap_or_default()
    }

    fn set_toggle(&self, sequence: &str) -> bool {
        let takes = sequence == "F12";
        if takes {
            *self.toggle.borrow_mut() = Some(sequence.to_owned());
        }
        takes
    }

    fn foreign_toggle(&self) -> String {
        self.foreign.borrow().clone()
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        ["F11", "F12"].contains(&sequence)
    }
}

impl Startup for Smallest {
    fn set_autostart(&self, enabled: bool) -> bool {
        self.autostart.set(Some(enabled));
        true
    }
}

// Everything else is the fallback of the core.
impl Notifications for Smallest {}
impl Themes for Smallest {}
impl Screens for Smallest {}

/// A font whose glyphs are blocks.
pub struct Blocks;

impl Source for Blocks {
    type Font = ();

    fn font(&self, _: Face) -> Option<()> {
        Some(())
    }

    fn glyph(&self, (): &(), character: char) -> Option<u32> {
        Some(character.into())
    }

    fn shape(&self, _: Face, _: &str) -> Vec<Piece<()>> {
        Vec::new()
    }

    fn same(&self, (): &(), (): &()) -> bool {
        true
    }

    fn corrects(&self, (): &(), _: f64) -> bool {
        false
    }

    fn raster(&self, (): &(), _: u32, _: Spot) -> Raster {
        Raster {
            left: 0,
            top: -12,
            width: 8,
            pixels: vec![u32::MAX; 8 * 14],
            own_colors: false,
        }
    }

    fn raster_text(&self, _: Face, _: &str, _: Spot) -> Raster {
        Raster::default()
    }
}

impl Letters for Blocks {
    fn size(&self, _: &Lettering, text: &str) -> (f64, f64) {
        (text.len() as f64 * 10.0, 20.0)
    }

    fn draw(&self, _: &Sign, room: Area, _: f64) -> Vec<u32> {
        vec![u32::MAX; (room.width * room.height) as usize]
    }
}
