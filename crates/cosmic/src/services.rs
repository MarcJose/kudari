// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of COSMIC, for an interface of the core.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use cosmic::Application;
use cosmic::iced::Color;
use cosmic::iced::clipboard::mime::AsMimeTypes;
use cosmic::widget;
use kudari_core::agent::Request;
use kudari_core::app::Effect;
use kudari_core::autostart;
use kudari_core::fonts;
use kudari_core::ini::IniFile;
use kudari_core::options::Options;
use kudari_core::pane::HintFiles;
use kudari_core::quads::Quads;
use kudari_core::runner::Front;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::start::Start;
use kudari_core::starter::Starter;
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;
use kudari_freedesktop::agents::{self, Agents, Answer};
use kudari_freedesktop::reply::Promise;
use kudari_freedesktop::settings;
use kudari_freedesktop::{Desktop as Linux, Program};
use kudari_freedesktop::{migrate, scripts};

use crate::fonts::{Choice, CosmicFonts};
use crate::post::{self, Mail};
use crate::screen;
use crate::shortcut::{self, Keys};
use crate::window;

/// The settings of this interface.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| settings::open("kudari-cosmic"));

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// A text on its way to the clipboard, with its colors as HTML where it has them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    pub html: Option<String>,
}

const HTML: &str = "text/html";

/// The names of plain text, the best one first.
pub const TEXTS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

impl AsMimeTypes for Copied {
    fn available(&self) -> Cow<'static, [String]> {
        let html = self.html.as_ref().map(|_| HTML);
        html.into_iter().chain(TEXTS).map(str::to_owned).collect()
    }

    fn as_bytes(&self, kind: &str) -> Option<Cow<'static, [u8]>> {
        let text = if kind == HTML { self.html.as_ref()? } else { &self.text };
        Some(text.clone().into_bytes().into())
    }
}

/// What was copied and selected, until the window brings it to the clipboard of the desktop: the
/// toolkit lets only a widget at it.
pub struct Board(Mutex<[Option<Copied>; 2]>);

pub static BOARD: Board = Board(Mutex::new([None, None]));

impl Board {
    fn put(&self, copied: Copied, target: Selection) {
        let [clipboard, primary] = &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let place = match target {
            Selection::Clipboard => clipboard,
            Selection::Primary => primary,
        };
        *place = Some(copied);
    }

    /// What goes to the clipboard, and what to the primary selection.
    pub fn take(&self) -> [Option<Copied>; 2] {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        let text = text.to_owned();
        self.put(Copied { text, html: None }, target);
    }

    fn copy_rich(&self, text: &str, html: &str) {
        let copied = Copied {
            text: text.to_owned(),
            html: Some(html.to_owned()),
        };
        self.put(copied, Selection::Clipboard);
    }

    /// Nothing: it comes through [`Front::asks_to_paste`].
    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

/// COSMIC. What it has to show waits until the window does it.
#[derive(Default)]
pub struct Cosmic {
    pub effects: RefCell<Vec<Effect>>,
    /// The window has the keyboard.
    pub focus: Cell<bool>,
    /// The names of the screens, with their width and height.
    pub screens: RefCell<Vec<(String, (i32, i32))>>,
    /// The terminals that wait for what is copied or selected.
    pub pastes: RefCell<Vec<(TerminalId, Selection)>>,
    /// What shines through the terminals is to be blurred.
    pub blur: Cell<bool>,
}

impl Front for Cosmic {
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
        self.pastes.borrow_mut().push((terminal, source));
        true
    }

    fn can_import(&self) -> bool {
        migrate::is_possible()
    }

    fn import(&self) -> bool {
        migrate::run(&*SETTINGS)
    }
}

impl Toolkit for Cosmic {
    type Choice = Choice;
    type Fonts = CosmicFonts;
    type Sheet = Quads;

    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Choice {
        Choice::new(
            settings,
            options,
            zoom,
            &cosmic::theme::active().cosmic().mono_font.family,
        )
    }

    fn fonts(&self, choice: &Choice) -> CosmicFonts {
        CosmicFonts::new(choice)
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

impl Clipboard for Cosmic {
    fn copy(&self, text: &str, target: Selection) {
        BOARD.copy(text, target);
    }

    fn copy_rich(&self, text: &str, html: &str) {
        BOARD.copy_rich(text, html);
    }

    fn paste(&self, source: Selection) -> String {
        BOARD.paste(source)
    }
}

impl Desktop for Cosmic {
    fn open_url(&self, url: &str) {
        kudari_freedesktop::open_url(url);
    }
}

impl Themes for Cosmic {
    /// The colors of the theme that the user chose for COSMIC.
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        if theme.is_some() {
            return None;
        }
        let theme = cosmic::theme::active();
        let theme = theme.cosmic();
        let (window, view) = (theme.background(false), theme.primary(false));
        let (accent, on_accent) = (hex(theme.accent.base.into()), hex(theme.accent.on.into()));
        Some(Palette {
            header_background: hex(window.base.into()),
            header_foreground: hex(window.on.into()),
            window_background: hex(window.base.into()),
            window_foreground: hex(window.on.into()),
            highlight: accent.clone(),
            highlight_text: on_accent,
            negative: hex(theme.destructive.base.into()),
            view_background: hex(view.base.into()),
            view_foreground: hex(view.on.into()),
            positive: hex(theme.success.base.into()),
            neutral: hex(theme.warning.base.into()),
            link: accent.clone(),
            visited: hex(theme.palette.accent_purple.into()),
            active: accent,
            inactive: hex(view.on.into()),
        })
    }
}

pub fn hex(color: Color) -> String {
    let [red, green, blue, _] = color.into_rgba8();
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// The screen in use, or the first one if COSMIC does not tell. At the start, the window knows of none
/// yet, and to ask would only hold it up.
fn active(outputs: Vec<String>, in_use: impl FnOnce() -> Option<String>) -> String {
    let asks = !outputs.is_empty();
    let in_use = asks.then(in_use).flatten().filter(|name| outputs.contains(name));
    in_use.or_else(|| outputs.into_iter().next()).unwrap_or_default()
}

impl Screens for Cosmic {
    fn outputs(&self) -> Vec<String> {
        self.screens.borrow().iter().map(|(name, _)| name.clone()).collect()
    }

    fn active_output(&self) -> String {
        active(self.outputs(), screen::in_use)
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let screens = self.screens.borrow();
        screens.iter().find(|(name, _)| name == output).map(|(_, size)| *size)
    }
}

impl Features for Cosmic {
    fn supports(&self, feature: Feature) -> bool {
        matches!(
            feature,
            Feature::PrimarySelection
                | Feature::Placement
                | Feature::Blur
                | Feature::Autostart
                | Feature::GlobalShortcut
                | Feature::Tray
                | Feature::RemoteCommands
                | Feature::KeyTables
        )
    }
}

/// The shortcuts that COSMIC reads, with the line for this program.
static KEYS: LazyLock<Option<Keys>> = LazyLock::new(|| {
    let folder = settings::folder()?;
    let data = std::env::var_os("XDG_DATA_DIRS").filter(|folders| !folders.is_empty());
    let data = data.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let data: Vec<_> = std::env::split_paths(&data).collect();
    Some(Keys::new(&folder, &data, Starter::current().word()))
});

impl GlobalShortcut for Cosmic {
    fn toggle(&self) -> String {
        KEYS.as_ref().and_then(Keys::toggle).unwrap_or_default()
    }

    fn set_toggle(&self, sequence: &str) -> bool {
        let set = KEYS.as_ref().is_some_and(|keys| keys.set_toggle(sequence));
        if set {
            DESKTOP.set_shortcut(sequence);
        }
        set
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        shortcut::supports(sequence)
    }

    fn foreign_toggle(&self) -> String {
        migrate::yakuake_shortcut()
    }
}

/// The autostart entry. Other desktops have an interface of their own.
const ENTRY: autostart::Entry = autostart::Entry {
    id: <window::Kudari as Application>::APP_ID,
    argument: Some(Start::SESSION),
    desktop: Some("COSMIC"),
};

impl Startup for Cosmic {
    fn autostart(&self) -> bool {
        autostart::is_on(ENTRY)
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        autostart::switch(ENTRY, enabled)
    }
}

impl Window for Cosmic {
    /// The window asks COSMIC for it, once it is open.
    fn set_blur(&self, enabled: bool) {
        self.blur.set(enabled);
    }

    fn set_tray_visible(&self, visible: bool) {
        if visible {
            DESKTOP.set_shortcut(&self.toggle());
        }
        DESKTOP.set_tray_visible(visible);
    }
}

/// An icon of Kudari, or that of any terminal where the theme does not have it, as before the
/// installation.
fn icon(own: &str, usual: &str) -> String {
    let known = widget::icon::from_name(own).fallback(None).path().is_some();
    (if known { own } else { usual }).to_owned()
}

/// Kudari as the desktop shows it.
fn program() -> Program {
    Program {
        id: <window::Kudari as Application>::APP_ID,
        name: "Kudari",
        icon: icon("io.github.marcjose.kudari.cosmic", "utilities-terminal"),
        tray_icon: icon(
            "io.github.marcjose.kudari.cosmic-symbolic",
            "utilities-terminal-symbolic",
        ),
        bus: None,
    }
}

/// The notifications and the tray.
pub static DESKTOP: LazyLock<Linux> = LazyLock::new(|| Linux::new(program(), |event| post::send(Mail::Desktop(event))));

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
    agents::name(<window::Kudari as Application>::APP_ID)
}

/// The way for AI agents and scripts to this window.
pub static AGENTS: LazyLock<Arc<Agents<Mailing>>> = LazyLock::new(|| {
    let agents = Agents::new(Mailing);
    agents.serve(&program());
    agents
});

impl Notifications for Cosmic {
    fn notify(&self, event: &str, text: &str) -> bool {
        DESKTOP.notify(event, text);
        true
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn only_known_screens_are_in_use() {
        let two = || vec!["DP-1".to_owned(), "DP-2".to_owned()];
        assert_eq!(active(two(), || Some("DP-2".to_owned())), "DP-2");
        assert_eq!(active(two(), || Some("DP-3".to_owned())), "DP-1");
        assert_eq!(active(two(), || None), "DP-1");
        assert_eq!(active(Vec::new(), || panic!("it takes a while")), "");
    }

    /// One test, as both share the board.
    #[test]
    fn copies_wait_for_the_window_and_pastes_ask_it() {
        let cosmic = Cosmic::default();
        cosmic.copy("first", Selection::Clipboard);
        cosmic.copy_rich("bold", "<b>bold</b>");
        cosmic.copy("selected", Selection::Primary);
        let [Some(copied), Some(selected)] = BOARD.take() else {
            panic!("two texts")
        };
        assert_eq!((selected.text.as_str(), &selected.html), ("selected", &None));
        assert!(!selected.available().contains(&"text/html".to_owned()));
        assert_eq!(selected.as_bytes("text/html"), None);
        assert_eq!(copied.available().first().map(String::as_str), Some("text/html"));
        assert_eq!(copied.as_bytes("text/html").as_deref(), Some(&b"<b>bold</b>"[..]));
        assert_eq!(copied.as_bytes("UTF8_STRING").as_deref(), Some(&b"bold"[..]));
        assert_eq!(BOARD.take(), [None, None], "each goes there once");

        assert!(cosmic.asks_to_paste(3, Selection::Primary));
        assert_eq!(cosmic.pastes.take(), [(3, Selection::Primary)]);
    }

    #[test]
    fn colors_come_from_the_theme() {
        let palette = Cosmic::default().palette(None).unwrap();
        let own = |color: &str| color.len() == 7 && color.starts_with('#');
        assert!(own(&palette.view_background) && own(&palette.highlight));
        assert_ne!(palette.view_background, palette.view_foreground);
        assert!(Cosmic::default().palette(Some("another")).is_none());
    }
}
