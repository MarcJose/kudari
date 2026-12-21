// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks of GNOME, for an interface of the core.

use std::cell::{Cell, RefCell};
use std::sync::LazyLock;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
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
use kudari_freedesktop::settings;

use crate::fonts::{Choice, GnomeFonts};
use crate::keys;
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
    /// How GNOME shows texts. Another one after a change of that.
    pub texts: RefCell<pango::Context>,
    pub shell: Shell,
}

impl Gnome {
    pub fn new(texts: pango::Context, shell: Shell) -> Self {
        Self {
            effects: RefCell::default(),
            focus: Cell::default(),
            texts: RefCell::new(texts),
            shell,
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
}

impl Toolkit for Gnome {
    type Choice = Choice;
    type Fonts = GnomeFonts;
    type Sheet = Picture;

    fn choice(&self, settings: &Settings, options: &Options, zoom: i32) -> Choice {
        Choice::new(settings, options, zoom, &self.texts.borrow())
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
    /// The colors of GNOME, light or dark as the user has them.
    fn palette(&self, theme: Option<&str>) -> Option<Palette> {
        theme.is_none().then(|| palette(adw::StyleManager::default().is_dark()))
    }
}

/// The colors that `libadwaita` has for windows, for texts in them, and for what they mean.
pub fn palette(dark: bool) -> Palette {
    let [window, header, view, text] = if dark {
        ["#222226", "#2e2e32", "#1d1d20", "#ffffff"]
    } else {
        ["#fafafb", "#ffffff", "#ffffff", "#333338"]
    };
    let [link, visited, negative, positive, neutral] = if dark {
        ["#81d0ff", "#fba7ff", "#ff938c", "#78e9ab", "#ffc252"]
    } else {
        ["#0461be", "#8939a4", "#c30000", "#007c3d", "#905400"]
    };
    Palette {
        header_background: header.into(),
        header_foreground: text.into(),
        window_background: window.into(),
        window_foreground: text.into(),
        highlight: "#3584e4".into(),
        highlight_text: "#ffffff".into(),
        negative: negative.into(),
        view_background: view.into(),
        view_foreground: text.into(),
        positive: positive.into(),
        neutral: neutral.into(),
        link: link.into(),
        visited: visited.into(),
        active: link.into(),
        inactive: text.into(),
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
            Feature::PrimarySelection => true,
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
}

// Everything else is the fallback of the core until this interface has it.
impl Notifications for Gnome {}
impl Window for Gnome {}
impl Startup for Gnome {}

#[cfg(test)]
mod tests {
    use kudari_core::colors::parse_color;

    use super::*;

    #[test]
    fn texts_stand_out_light_and_dark() {
        let bright = |color: &str| {
            let color = parse_color(color).unwrap();
            u32::from(color.r) + u32::from(color.g) + u32::from(color.b)
        };
        for dark in [false, true] {
            let palette = palette(dark);
            let (text, view) = (bright(&palette.view_foreground), bright(&palette.view_background));
            assert_eq!(text > view, dark);
            for sign in [&palette.negative, &palette.positive, &palette.neutral, &palette.link] {
                assert!(bright(sign).abs_diff(view) > 150, "{sign}");
            }
        }
    }
}
