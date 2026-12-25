// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of Windows, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use kudari_core::agent::Request;
use kudari_core::app::Effect;
use kudari_core::callers::{self, Agents, Answer};
use kudari_core::fonts;
use kudari_core::handoff::Promise;
use kudari_core::ini::IniFile;
use kudari_core::options::Options;
use kudari_core::pane::HintFiles;
use kudari_core::quads::Quads;
use kudari_core::runner::Front;
use kudari_core::scripted;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::{Settings, Store};
use kudari_core::surface::Toolkit;
use kudari_core::theme::Palette;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_text::TextLayout;

use crate::fonts::{Choice, WindowsFonts};
use crate::notices;
use crate::post::{self, Mail};
use crate::startup::ENTRY;
use crate::system::{self, BOARD};

/// The shortcut from anywhere without a setting. F12 alone belongs to the debugger.
pub const DEFAULT_TOGGLE: &str = "Ctrl+F12";

/// Where the shortcut from anywhere is in the settings.
const TOGGLE: (&str, &str) = ("Shortcuts", "toggle-window-state");

/// The settings of this interface, apart from those of an installed Kudari, as long as it is no
/// part of a release.
static SETTINGS: LazyLock<IniFile> = LazyLock::new(|| {
    let file = settings_file(std::env::var_os("APPDATA"));
    // Changes close together, as of a slider, go to the file together.
    IniFile::open(&file).with_delay(Duration::from_millis(400))
});

/// Where the settings are. They name the program that a terminal runs, so without a directory of
/// the user they stay in memory: a shared one, as for temporary files, could hold those of others.
fn settings_file(folder: Option<OsString>) -> PathBuf {
    let folder = folder.map(PathBuf::from).filter(|folder| folder.is_absolute());
    // A device and no directory, so nothing is read or written below it.
    let folder = folder.unwrap_or_else(|| PathBuf::from(r"\\.\NUL"));
    folder.join("Kudari-WinUI").join("kudari.ini")
}

/// Writes the changes of the settings that wait, before Kudari ends.
pub fn flush_settings() {
    SETTINGS.flush();
}

/// Windows. What it has to show waits until the window does it.
#[derive(Default)]
pub struct Windows {
    pub effects: RefCell<Vec<Effect>>,
    pub dark: Cell<bool>,
    /// The icon beside the clock shows.
    pub tray: Cell<bool>,
    pub blurred: Cell<bool>,
    /// The window slides in as it shows now.
    pub slides: Cell<bool>,
}

impl Front for Windows {
    fn store(&self) -> &dyn Store {
        &*SETTINGS
    }

    fn has_focus(&self) -> bool {
        system::has_focus()
    }

    fn show(&self, effect: Effect) {
        self.effects.borrow_mut().push(effect);
    }
}

impl Toolkit for Windows {
    type Choice = Choice;
    type Fonts = WindowsFonts;
    type Sheet = Quads;

    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Choice {
        Choice::new(settings, options, zoom)
    }

    fn fonts(&self, choice: &Choice) -> WindowsFonts {
        WindowsFonts::new(choice)
    }

    fn cell(&self, choice: &Choice, spacing: i32, ratio: f64) -> fonts::Cell {
        choice.cell(spacing, ratio)
    }

    fn text_size(&self, choice: &Choice, text: &str) -> (f64, f64) {
        let metrics = TextLayout::new(text, &choice.format(), 10_000.0, 10_000.0).metrics();
        (
            metrics.width_including_trailing_whitespace.into(),
            metrics.height.into(),
        )
    }

    fn hint_files(&self) -> impl FnOnce(TerminalId, HintFiles) + Send + 'static {
        |terminal, files| post::send(Mail::HintFiles(terminal, files))
    }

    fn double_click(&self) -> Duration {
        system::double_click_time()
    }

    fn blink(&self) -> Duration {
        system::blink_time().unwrap_or_default()
    }
}

impl Clipboard for Windows {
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

impl Notifications for Windows {
    fn notify(&self, event: &str, text: &str) -> bool {
        notices::notify(event, text)
    }
}

impl Desktop for Windows {
    /// Windows opens files with the program it has for them, which starts programs too, so
    /// whatever comes here passes the check of the core once more.
    fn open_url(&self, url: &str) {
        let schemes = kudari_core::terminal::options().unwrap_or_default().link_schemes;
        if let Some(target) = kudari_core::links::openable(url, &schemes) {
            system::open(&target);
        }
    }
}

impl Themes for Windows {
    /// The colors that the controls of Windows have, with the accent that the user chose.
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        if theme.is_some() {
            return None;
        }
        let dark = self.dark.get();
        let pick = |in_dark: &str, in_light: &str| if dark { in_dark } else { in_light }.to_owned();
        let accent = accent(dark).unwrap_or_else(|| pick("#4cc2ff", "#005fb8"));
        Some(Palette {
            header_background: pick("#202020", "#f3f3f3"),
            header_foreground: pick("#ffffff", "#1a1a1a"),
            window_background: pick("#202020", "#f3f3f3"),
            window_foreground: pick("#ffffff", "#1a1a1a"),
            highlight: accent.clone(),
            highlight_text: pick("#000000", "#ffffff"),
            negative: pick("#ff99a4", "#c42b1c"),
            view_background: pick("#1e1e1e", "#ffffff"),
            view_foreground: pick("#ffffff", "#1a1a1a"),
            positive: pick("#6ccb5f", "#0f7b0f"),
            neutral: pick("#fce100", "#9d5d00"),
            link: pick("#99ebff", "#003e92"),
            visited: pick("#d7a5ff", "#6b2fa0"),
            active: accent,
            inactive: pick("#9d9d9d", "#5f5f5f"),
        })
    }
}

/// The accent of Windows in the shade that its controls take for it.
fn accent(dark: bool) -> Option<String> {
    let shade = if dark {
        UIColorType::AccentLight2
    } else {
        UIColorType::AccentDark1
    };
    let color = UISettings::new().ok()?.GetColorValue(shade).ok()?;
    Some(format!("#{:02x}{:02x}{:02x}", color.R, color.G, color.B))
}

impl Screens for Windows {
    fn outputs(&self) -> Vec<String> {
        system::monitors().into_iter().map(|screen| screen.name).collect()
    }

    fn pointer_output(&self) -> Option<String> {
        Some(system::pointer_monitor().name)
    }

    fn active_output(&self) -> String {
        system::monitors()
            .into_iter()
            .next()
            .map_or_default(|screen| screen.name)
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let screen = system::monitors().into_iter().find(|screen| screen.name == output)?;
        let [left, top, right, bottom] = screen.free;
        let side = |length: i32| (f64::from(length) / screen.ratio) as i32;
        Some((side(right - left), side(bottom - top)))
    }
}

impl Window for Windows {
    fn slide(&self) {
        self.slides.set(true);
    }

    fn animates(&self) -> bool {
        system::animates()
    }

    fn set_blur(&self, enabled: bool) {
        self.blurred.set(enabled);
    }

    fn set_tray_visible(&self, visible: bool) {
        self.tray.set(visible);
    }
}

impl GlobalShortcut for Windows {
    fn toggle(&self) -> String {
        SETTINGS.read(TOGGLE.0, TOGGLE.1, DEFAULT_TOGGLE)
    }

    /// Keeps the shortcut before if Windows refuses the new one, which another program has.
    fn set_toggle(&self, sequence: &str) -> bool {
        let taken = system::listen_to(sequence);
        if taken {
            SETTINGS.write(TOGGLE.0, TOGGLE.1, sequence);
        } else {
            system::listen_to(&self.toggle());
        }
        taken
    }

    fn supports_toggle(&self, sequence: &str) -> bool {
        system::supports_shortcut(sequence)
    }
}

impl Startup for Windows {
    fn autostart(&self) -> bool {
        ENTRY.is_on()
    }

    fn set_autostart(&self, enabled: bool) -> bool {
        ENTRY.set(enabled)
    }
}

/// Brings what the agents and scripts ask for to the thread of the windows.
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

/// The AI agents that are connected, and the scripts. An installed Kudari that runs has them first.
pub static AGENTS: LazyLock<Arc<Agents<Mailing>>> = LazyLock::new(|| Agents::new(Mailing));

impl Features for Windows {
    fn supports(&self, feature: Feature) -> bool {
        matches!(
            feature,
            Feature::ShellIntegration
                | Feature::KeyTables
                | Feature::ColorScheme
                | Feature::KeepAbove
                | Feature::Autostart
                | Feature::Tray
                | Feature::Blur
                | Feature::GlobalShortcut
                | Feature::Placement
                | Feature::Renderer
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_stay_with_the_user() {
        let name = r"Kudari-WinUI\kudari.ini";
        let file = |folder: &str| settings_file(Some(folder.into()));
        assert_eq!(
            file(r"C:\Users\me\AppData\Roaming"),
            PathBuf::from(r"C:\Users\me\AppData\Roaming").join(name)
        );
        // Without a directory, they work all the same, but reach no file.
        for folder in [None, Some(OsString::new()), Some("here".into())] {
            let file = settings_file(folder);
            let settings = IniFile::open(&file);
            settings.write("Window", "Width", "50");
            settings.flush();
            assert_eq!(settings.read("Window", "Width", ""), "50");
            let kept = std::fs::read(&file).unwrap_or_default();
            assert!(kept.is_empty(), "{}", file.display());
        }
    }
}
