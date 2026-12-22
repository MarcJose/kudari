// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of macOS, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use kudari_core::app::Effect;
use kudari_core::fonts;
use kudari_core::ini::IniFile;
use kudari_core::options::Options;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Front;
use kudari_core::services::{
    Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::surface::Toolkit;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypeString, NSWorkspace};
use objc2_foundation::{NSString, NSURL};

use crate::fonts::{Choice, MacFonts};
use crate::picture::Picture;
use crate::post::{self, Mail};

/// The settings of Kudari for macOS.
static SETTINGS: LazyLock<IniFile> =
    LazyLock::new(|| IniFile::open(&settings_path()).with_delay(Duration::from_millis(400)));

/// Where the settings are: with those of other programs of the user. Without a home directory they
/// stay in memory: a shared one, as for temporary files, could hold those of others.
fn settings_path() -> PathBuf {
    let folder = std::env::home_dir().map_or_else(
        || PathBuf::from("/dev/null"),
        |home| home.join("Library/Application Support/Kudari"),
    );
    folder.join("kudari.ini")
}

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// The clipboard for the threads of the terminals: only the main thread uses the one of macOS.
pub struct Board;

pub static BOARD: Board = Board;

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        post::send(Mail::Copy(target, text.to_owned(), None));
    }

    fn copy_rich(&self, text: &str, html: &str) {
        post::send(Mail::Copy(Selection::Clipboard, text.to_owned(), Some(html.to_owned())));
    }

    /// Nothing: the main thread reads it.
    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

/// What is selected, which macOS has no clipboard for: it stays in Kudari.
static SELECTED: Mutex<String> = Mutex::new(String::new());

/// Brings a text to the clipboard, with its colors for programs that take them.
pub fn copy(target: Selection, text: &str, html: Option<&str>) {
    if target == Selection::Primary {
        text.clone_into(&mut SELECTED.lock().unwrap_or_else(PoisonError::into_inner));
        return;
    }
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: names of kinds that AppKit gives.
    let (plain, rich) = unsafe { (NSPasteboardTypeString, NSPasteboardTypeHTML) };
    if let Some(html) = html {
        board.setString_forType(&NSString::from_str(html), rich);
    }
    board.setString_forType(&NSString::from_str(text), plain);
}

/// The text on the clipboard, or what is selected.
fn paste(source: Selection) -> String {
    if source == Selection::Primary {
        return SELECTED.lock().unwrap_or_else(PoisonError::into_inner).clone();
    }
    // SAFETY: as above.
    let plain = unsafe { NSPasteboardTypeString };
    let text = NSPasteboard::generalPasteboard().stringForType(plain);
    text.map_or_default(|text| text.to_string())
}

/// macOS. What it has to show waits until the window does it.
#[derive(Default)]
pub struct Mac {
    pub effects: RefCell<Vec<Effect>>,
    /// The window has the keyboard.
    pub focus: Cell<bool>,
}

impl Front for Mac {
    fn store(&self) -> &dyn Store {
        &*SETTINGS
    }

    fn has_focus(&self) -> bool {
        self.focus.get()
    }

    fn show(&self, effect: Effect) {
        self.effects.borrow_mut().push(effect);
    }

    /// The main thread reads the clipboard at once.
    fn asks_to_paste(&self, _: TerminalId, _: Selection) -> bool {
        false
    }
}

impl Toolkit for Mac {
    type Choice = Choice;
    type Fonts = MacFonts;
    type Sheet = Picture;

    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Choice {
        Choice::new(settings, options, zoom)
    }

    fn fonts(&self, choice: &Choice) -> MacFonts {
        MacFonts::new(choice)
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

impl Clipboard for Mac {
    fn copy(&self, text: &str, target: Selection) {
        copy(target, text, None);
    }

    fn copy_rich(&self, text: &str, html: &str) {
        copy(Selection::Clipboard, text, Some(html));
    }

    fn paste(&self, source: Selection) -> String {
        paste(source)
    }
}

impl Desktop for Mac {
    fn open_url(&self, url: &str) {
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }
}

// What the parts after this one bring; until then the fallback of the core.
impl Themes for Mac {}
impl Screens for Mac {}
impl Window for Mac {}
impl Features for Mac {}
impl GlobalShortcut for Mac {}
impl Notifications for Mac {}
impl Startup for Mac {}
