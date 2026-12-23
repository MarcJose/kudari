// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of macOS, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use kudari_core::agent::Request;
use kudari_core::app::Effect;
use kudari_core::callers::{self, Agents, Answer};
use kudari_core::fonts;
use kudari_core::handoff::Promise;
use kudari_core::i18n::tr;
use kudari_core::ini::IniFile;
use kudari_core::options::Options;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Front;
use kudari_core::scripted;
use kudari_core::services::Feature;
use kudari_core::services::{
    Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypeString, NSWorkspace};
use objc2_foundation::{MainThreadMarker, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::fonts::{Choice, MacFonts};
use crate::hotkey;
use crate::keys;
use crate::look;
use crate::notices;
use crate::picture::Picture;
use crate::post::{self, Mail};
use crate::screens;
use crate::tray::Tray;

/// The key that opens and closes the window until the user chooses another.
pub const DEFAULT_TOGGLE: &str = "F12";

/// The settings of Kudari for macOS.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| {
    IniFile::open(&settings_path())
        .with_delay(Duration::from_millis(400))
        .with_shortcuts(keys::SHORTCUTS)
});

/// Where the settings are: with those of other programs of the user. Without a home directory they
/// stay in memory: a shared one, as for temporary files, could hold those of others.
fn settings_path() -> PathBuf {
    let folder = std::env::home_dir().map_or_else(
        || PathBuf::from("/dev/null"),
        |home| home.join("Library/Application Support/Kudari"),
    );
    folder.join("kudari.ini")
}

pub fn store() -> &'static dyn Store {
    &*SETTINGS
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
    /// The window slides in as it shows now.
    pub slides: Cell<bool>,
    /// What shines through the terminals is blurred.
    pub blurs: Cell<bool>,
    /// The icon in the menu bar, while it shows.
    pub tray: RefCell<Option<Tray>>,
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

/// The screens by the names that macOS shows, as the settings count them.
impl Screens for Mac {
    fn outputs(&self) -> Vec<String> {
        MainThreadMarker::new()
            .map_or_default(|mtm| screens::all(mtm).iter().map(|screen| screens::name(screen)).collect())
    }

    fn pointer_output(&self) -> Option<String> {
        screens::under_pointer(MainThreadMarker::new()?).map(|screen| screens::name(&screen))
    }

    fn active_output(&self) -> String {
        MainThreadMarker::new()
            .and_then(screens::main)
            .map_or_default(|screen| screens::name(&screen))
    }

    /// What the menu bar and the Dock leave free.
    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let free = screens::named(MainThreadMarker::new()?, output)?.visibleFrame().size;
        Some((free.width as i32, free.height as i32))
    }
}

impl Window for Mac {
    fn slide(&self) {
        self.slides.set(true);
    }

    /// Unless the user wants less motion in the settings for accessibility.
    fn animates(&self) -> bool {
        !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    fn set_blur(&self, enabled: bool) {
        self.blurs.set(enabled);
    }

    fn set_color_scheme(&self, scheme: &str) {
        if let Some(mtm) = MainThreadMarker::new() {
            look::set_scheme(scheme, mtm);
        }
    }

    fn set_tray_visible(&self, visible: bool) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let mut tray = self.tray.borrow_mut();
        if !visible {
            *tray = None;
        } else if tray.is_none() {
            let icon = Tray::new(mtm);
            icon.set_shortcut(&self.toggle(), mtm);
            *tray = Some(icon);
        }
    }
}

/// A hot key of Carbon, which Kudari keeps in its settings, as under Windows.
impl GlobalShortcut for Mac {
    fn toggle(&self) -> String {
        SETTINGS.read("Shortcuts", "toggle-window-state", DEFAULT_TOGGLE)
    }

    /// Keeps the shortcut before where macOS refuses the new one.
    fn set_toggle(&self, sequence: &str) -> bool {
        if !hotkey::register(sequence) {
            eprintln!("kudari: macOS refused the shortcut {sequence}");
            hotkey::register(&self.toggle());
            return false;
        }
        SETTINGS.write("Shortcuts", "toggle-window-state", sequence);
        if let (Some(tray), Some(mtm)) = (&*self.tray.borrow(), MainThreadMarker::new()) {
            tray.set_shortcut(sequence, mtm);
        }
        true
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        hotkey::supported(sequence)
    }

    fn toggle_hint(&self) -> Option<String> {
        // The keys at the top change the brightness and the like, unless the user wants it otherwise.
        Some(tr(
            "@info",
            "On most Mac keyboards, the function keys work only together with the fn key: press fn and F12. You can change that in the System Settings.",
        ))
    }
}

/// Brings what the agents and scripts ask for to the main thread.
pub struct Mailing;

impl scripted::Window for Mailing {
    fn call(&self, call: scripted::Call) {
        post::send(Mail::Script(call));
    }
}

impl callers::Window for Mailing {
    fn request(&self, agent: String, request: Request, promise: Promise<Answer>) {
        post::send(Mail::Agent(agent, request, promise));
    }

    fn gone(&self, agent: String) {
        post::send(Mail::Left(agent));
    }
}

/// The AI agents that are connected.
pub static AGENTS: LazyLock<Arc<Agents<Mailing>>> = LazyLock::new(|| Agents::new(Mailing));

impl Features for Mac {
    fn supports(&self, feature: Feature) -> bool {
        // A program without a bundle is no login item.
        let autostart = feature == Feature::Autostart && notices::has_bundle();
        autostart
            || matches!(
                feature,
                Feature::KeyTables
                    | Feature::KeepAbove
                    | Feature::ColorScheme
                    | Feature::Blur
                    | Feature::Tray
                    | Feature::GlobalShortcut
                    | Feature::Placement
            )
    }
}

/// The colors of macOS, light or dark. It has no others to choose from.
impl Themes for Mac {
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        MainThreadMarker::new()
            .filter(|_| theme.is_none())
            .and_then(look::palette)
    }
}

impl Notifications for Mac {
    fn notify(&self, event: &str, text: &str) -> bool {
        notices::notify(event, text);
        true
    }
}

/// Kudari.app as a login item, which the user sees in the settings of macOS as well.
impl Startup for Mac {
    fn autostart(&self) -> bool {
        login_item() == SMAppServiceStatus::Enabled
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        // SAFETY: Kudari runs from a bundle, or the call fails.
        let done = unsafe {
            let item = SMAppService::mainAppService();
            if enabled {
                item.registerAndReturnError()
            } else {
                item.unregisterAndReturnError()
            }
        };
        if let Err(error) = &done {
            eprintln!("kudari: macOS refused the login item: {}", error.localizedDescription());
        }
        done.is_ok()
    }

    fn autostart_note(&self) -> String {
        if login_item() == SMAppServiceStatus::RequiresApproval {
            return tr(
                "@info",
                "macOS has switched this off for Kudari. You can switch it on again with the login items in the System Settings.",
            );
        }
        String::new()
    }
}

/// What macOS says of Kudari as a login item.
fn login_item() -> SMAppServiceStatus {
    // SAFETY: a plain question.
    unsafe { SMAppService::mainAppService().status() }
}
