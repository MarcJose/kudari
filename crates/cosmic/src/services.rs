// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of COSMIC, for an interface of the core.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use cosmic::Application;
use cosmic::iced::Color;
use cosmic::iced::clipboard::mime::AsMimeTypes;
use cosmic::widget;
use kudari_core::agent::Request;
use kudari_core::app::Effect;
use kudari_core::autostart;
use kudari_core::fonts;
use kudari_core::i18n::tr_arg;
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
use kudari_core::starter::Starter;
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;
use kudari_freedesktop::agents::{self, Agents, Answer};
use kudari_freedesktop::reply::Promise;
use kudari_freedesktop::{Desktop as Linux, Program};

use crate::fonts::{Choice, CosmicFonts};
use crate::post::{self, Mail};
use crate::screen;
use crate::shortcut::{self, Keys};
use crate::window::{self, Start};

/// The settings of this interface, apart from those of the one with Qt: both can be installed, and
/// each one keeps its file in memory while it runs.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| {
    let folder = config_folder(std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir());
    let file = settings_file(folder.as_deref());
    if let Some(folder) = folder
        && let Err(error) = adopt(&folder.join("kudarirc"), &file)
    {
        eprintln!("kudari: the settings of the interface with Qt could not be read: {error}");
    }
    // Changes close together, as of a slider, go to the file together.
    IniFile::open(&file).with_delay(Duration::from_millis(400))
});

/// Where the settings are. They name the program that a terminal runs, so without a directory of
/// the user they stay in memory: a shared one, as for temporary files, could hold those of others.
fn settings_file(folder: Option<&Path>) -> PathBuf {
    // No directory, so nothing is read or written below it.
    let folder = folder.unwrap_or(Path::new("/dev/null"));
    folder.join("kudari-cosmic").join("kudari.ini")
}

/// Begins with the settings of the interface with Qt, for who used that before. It writes the same
/// names and values. The welcome still comes, as the shortcut from anywhere is set another way here.
fn adopt(other: &Path, file: &Path) -> std::io::Result<()> {
    if file.exists() || !other.exists() {
        return Ok(());
    }
    let welcome = |line: &&str| !line.trim_start().starts_with("FirstRun");
    let text: String = std::fs::read_to_string(other)?
        .lines()
        .filter(welcome)
        .flat_map(|line| [line, "\n"])
        .collect();
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, text)
}

/// The folder of the user for settings. The home directory comes from the user database where
/// `HOME` is missing.
fn config_folder(config: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    let absolute = |folder: &PathBuf| folder.is_absolute();
    let folder = config.map(PathBuf::from).filter(absolute);
    folder.or_else(|| home.filter(absolute).map(|home| home.join(".config")))
}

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

impl AsMimeTypes for Copied {
    fn available(&self) -> Cow<'static, [String]> {
        let html = self.html.as_ref().map(|_| HTML);
        let text = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
        html.into_iter().chain(text).map(str::to_owned).collect()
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
        )
    }
}

/// The shortcuts that COSMIC reads, with the line for this program.
static KEYS: LazyLock<Option<Keys>> = LazyLock::new(|| {
    let folder = config_folder(std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir())?;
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
            DESKTOP.set_hint(hint(sequence));
        }
        set
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        shortcut::supports(sequence)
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
            DESKTOP.set_hint(hint(&self.toggle()));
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

/// What the icon in the tray says about the shortcut that opens the window.
fn hint(shortcut: &str) -> String {
    if shortcut.is_empty() {
        return String::new();
    }
    tr_arg("@info", "<shortcut>%1</shortcut> shows the window", shortcut)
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

/// Passes on what AI agents ask for.
pub struct Mailing;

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

/// The way for AI agents to this window.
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

    #[test]
    fn settings_are_only_in_a_directory_of_the_user() {
        let file = |config: Option<&str>, home: Option<&str>| {
            settings_file(config_folder(config.map(Into::into), home.map(Into::into)).as_deref())
        };
        let name = "kudari-cosmic/kudari.ini";
        assert_eq!(file(Some("/config"), Some("/home/me")), Path::new("/config").join(name));
        let usual = Path::new("/home/me/.config").join(name);
        assert_eq!(file(None, Some("/home/me")), usual);
        assert_eq!(file(Some("config"), Some("/home/me")), usual, "relative to nothing");
        assert_eq!(file(Some(""), Some("/home/me")), usual);
        // Without one, they work all the same, but reach no file.
        for home in [None, Some(""), Some("here")] {
            let file = file(None, home);
            let settings = IniFile::open(&file);
            settings.write("Window", "Width", "50");
            settings.flush();
            assert_eq!(settings.read("Window", "Width", ""), "50");
            assert!(std::fs::read(&file).is_err(), "{}", file.display());
            assert!(file.starts_with("/dev/null"));
        }
    }

    #[test]
    fn the_settings_begin_with_those_of_the_interface_with_qt() {
        let folder = std::env::temp_dir().join(format!("kudari-cosmic-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (other, file) = (folder.join("kudarirc"), settings_file(Some(&folder)));
        adopt(&other, &file).unwrap();
        assert!(!file.exists(), "there are none");
        std::fs::write(
            &other,
            "[Dialogs]\nConfirmQuit=false\nFirstRun=false\n\n[Window]\nHeight=70\n",
        )
        .unwrap();
        adopt(&other, &file).unwrap();
        let settings = Settings::load(&IniFile::open(&file));
        assert_eq!((settings.height, settings.confirm_quit), (70, false));
        assert!(settings.first_run, "the welcome sets the shortcut");
        // Only the first time.
        std::fs::write(&other, "[Window]\nHeight=30\n").unwrap();
        adopt(&other, &file).unwrap();
        assert_eq!(Settings::load(&IniFile::open(&file)).height, 70);
        let _ = std::fs::remove_dir_all(&folder);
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
