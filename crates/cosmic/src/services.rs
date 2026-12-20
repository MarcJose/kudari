// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of COSMIC, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use cosmic::iced::Color;
use kudari_core::app::Effect;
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
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;

use crate::fonts::{Choice, CosmicFonts};
use crate::post::{self, Mail};

/// The settings of this interface, apart from those of an installed Kudari, as long as it is no
/// part of a release.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| {
    // The home directory comes from the user database where `HOME` is missing.
    let file = settings_file(std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir());
    // Changes close together, as of a slider, go to the file together.
    IniFile::open(&file).with_delay(Duration::from_millis(400))
});

/// Where the settings are. They name the program that a terminal runs, so without a directory of
/// the user they stay in memory: a shared one, as for temporary files, could hold those of others.
fn settings_file(config: Option<OsString>, home: Option<PathBuf>) -> PathBuf {
    let absolute = |folder: &PathBuf| folder.is_absolute();
    let folder = config.map(PathBuf::from).filter(absolute);
    let folder = folder.or_else(|| home.filter(absolute).map(|home| home.join(".config")));
    // No directory, so nothing is read or written below it.
    let folder = folder.unwrap_or_else(|| PathBuf::from("/dev/null"));
    folder.join("kudari-cosmic").join("kudari.ini")
}

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// What was copied and selected within Kudari; the clipboard of the desktop follows.
pub struct Board(Mutex<[String; 2]>);

pub static BOARD: Board = Board(Mutex::new([String::new(), String::new()]));

impl Board {
    fn at<R>(&self, target: Selection, action: impl FnOnce(&mut String) -> R) -> R {
        let [clipboard, primary] = &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        action(match target {
            Selection::Clipboard => clipboard,
            Selection::Primary => primary,
        })
    }
}

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        self.at(target, |place| text.clone_into(place));
    }

    fn paste(&self, source: Selection) -> String {
        self.at(source, |place| place.clone())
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
}

impl Toolkit for Cosmic {
    type Choice = Choice;
    type Fonts = CosmicFonts;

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

fn hex(color: Color) -> String {
    let [red, green, blue, _] = color.into_rgba8();
    format!("#{red:02x}{green:02x}{blue:02x}")
}

impl Screens for Cosmic {
    fn outputs(&self) -> Vec<String> {
        self.screens.borrow().iter().map(|(name, _)| name.clone()).collect()
    }

    /// The first one: which one is in use, COSMIC does not tell a window that is not open yet.
    fn active_output(&self) -> String {
        self.outputs().into_iter().next().unwrap_or_default()
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let screens = self.screens.borrow();
        screens.iter().find(|(name, _)| name == output).map(|(_, size)| *size)
    }
}

impl Features for Cosmic {
    fn supports(&self, feature: Feature) -> bool {
        matches!(feature, Feature::PrimarySelection | Feature::Placement)
    }
}

// Everything else is the fallback of the core until this interface has it.
impl Notifications for Cosmic {}
impl Window for Cosmic {}
impl GlobalShortcut for Cosmic {}
impl Startup for Cosmic {}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn settings_are_only_in_a_directory_of_the_user() {
        let file =
            |config: Option<&str>, home: Option<&str>| settings_file(config.map(Into::into), home.map(Into::into));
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
    fn the_selection_stays_apart_from_the_clipboard() {
        let cosmic = Cosmic::default();
        cosmic.copy("copied", Selection::Clipboard);
        cosmic.copy("selected", Selection::Primary);
        assert_eq!(cosmic.paste(Selection::Clipboard), "copied");
        assert_eq!(cosmic.paste(Selection::Primary), "selected");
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
