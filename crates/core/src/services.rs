// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What a front end provides of its platform: the clipboard, notifications, opening links,
//! the colors of the desktop theme, the screens and the window on them, and the global
//! shortcut. The core asks through these traits, so every platform answers in its own way:
//! KDE Plasma through Qt, KDE Frameworks and D-Bus, Windows through its own interfaces.
//!
//! Only the clipboard and opening addresses are a must. Everything else has a fallback here, so
//! that a new desktop starts with little and adds what it learns, and [`Features`] tells the
//! settings what there is to set.

use crate::links;
use crate::theme::Palette;

/// Where copied text goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// What Ctrl+C and Ctrl+V use.
    Clipboard,
    /// The selection that a middle click pastes. Platforms without one ignore it.
    Primary,
}

/// The clipboard, and the primary selection where the platform has one.
pub trait Clipboard {
    /// Puts plain text there.
    fn copy(&self, text: &str, target: Selection);
    /// Copies to the clipboard with formatting for programs that take it.
    fn copy_rich(&self, text: &str, _html: &str) {
        self.copy(text, Selection::Clipboard);
    }
    /// The text that lies there, or nothing.
    fn paste(&self, source: Selection) -> String;
}

/// Messages outside of the window.
pub trait Notifications {
    /// Shows a notification. `event` names its kind, such as `bell`, for the settings of
    /// the platform. False where there are none: the window then shows the text.
    fn notify(&self, _event: &str, _text: &str) -> bool {
        false
    }
}

/// What Kudari hands on to other programs.
pub trait Desktop {
    /// Opens a web address, or a file or folder with the program the user chose for it.
    fn open_url(&self, url: &str);
    /// Searches the web with the search engine the user chose: the one of the desktop, or the
    /// one of the `WebSearchUrl` setting, whose address is `engine`.
    fn web_search(&self, words: &str, engine: &str) {
        if let Some(url) = links::web_search(engine, words) {
            self.open_url(&url);
        }
    }
}

/// The themes of the desktop, for the colors of the terminals.
pub trait Themes {
    /// The colors of an installed theme, or of the active one for `None`.
    /// Without them, the terminals keep colors of their own.
    fn palette(&self, _theme: Option<&str>) -> Option<Palette> {
        None
    }
    /// The installed themes as id and name.
    fn installed(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// The connected screens, for the place of the window.
pub trait Screens {
    /// The names of the connected screens, in the order of the `Screen` setting.
    fn outputs(&self) -> Vec<String> {
        Vec::new()
    }
    /// The screen under the mouse pointer, if the platform tells.
    fn pointer_output(&self) -> Option<String> {
        None
    }
    /// The screen with the active window, or nothing where the desktop chooses the screen.
    fn active_output(&self) -> String {
        String::new()
    }
    /// The size of the area that panels and task bars leave free on a screen.
    fn work_area(&self, _output: &str) -> Option<(i32, i32)> {
        None
    }
}

/// What the core asks of the window beyond opening and closing it.
pub trait Window {
    /// Lets the window slide in from the edge of the screen when it shows next.
    fn slide(&self) {}
    /// Whether the system lets windows animate, where the window slides in by itself: the
    /// user can switch that off, as under Windows with "Animation effects".
    fn animates(&self) -> bool {
        true
    }
    /// Blurs what shines through the translucent window.
    fn set_blur(&self, _enabled: bool) {}
    /// Light or dark as the `ColorScheme` setting says, where the front end chooses that.
    fn set_color_scheme(&self, _scheme: &str) {}
    /// Keeps the window above all others or lets them cover it, `left` from the left edge
    /// of the screen `output`; `below` puts it under other windows while a dialog of Kudari is open.
    /// Only where the window does not place itself.
    fn place(&self, _output: &str, _keep_above: bool, _left: i32, _below: bool) {}
    /// Shows the icon in the system tray or takes it away.
    fn set_tray_visible(&self, _visible: bool) {}
}

/// Starting with the session of the user.
pub trait Startup {
    /// Whether the session starts Kudari, as the system has it now.
    fn autostart(&self) -> bool {
        false
    }
    /// Lets the session start Kudari, or no longer. Returns false on failure.
    fn set_autostart(&self, _enabled: bool) -> bool {
        false
    }
    /// Why the switch for it cannot change it now, as the settings page shows it, or nothing.
    fn autostart_note(&self) -> String {
        String::new()
    }
}

/// A line for the configuration of a desktop that takes shortcuts only from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyLine {
    pub line: String,
    /// The file it belongs in, as the user is to read it.
    pub file: String,
    /// Whether it has to be in the section `binds` of that file.
    pub in_binds: bool,
}

/// The shortcut that works from anywhere.
pub trait GlobalShortcut {
    /// The key sequence that opens and closes the window from anywhere, or nothing where the
    /// user gives `kudari` a key in the settings of the desktop: a second start opens and
    /// closes the window of the first one.
    fn toggle(&self) -> String {
        String::new()
    }
    /// Makes `sequence` the shortcut. False if the system refused it, which then keeps the
    /// one before.
    fn set_toggle(&self, _sequence: &str) -> bool {
        false
    }
    /// Whether the system can take `sequence` as a shortcut at all; a refused one that it can
    /// take is held by another program.
    fn supports_toggle(&self, _sequence: &str) -> bool {
        true
    }
    /// The line that makes F12 start `kudari` again, where the desktop takes no shortcut from
    /// programs but Kudari knows its configuration.
    fn key_line(&self) -> Option<KeyLine> {
        None
    }
    /// What to know about the keyboard before choosing the shortcut, for the first start.
    fn toggle_hint(&self) -> Option<String> {
        None
    }
    /// The sequence of another drop-down terminal, which the first start offers to take over.
    fn foreign_toggle(&self) -> String {
        String::new()
    }
}

/// What only some desktops have, by the names the settings pages ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// Themes of the desktop, with the border and background of the window.
    Skins,
    /// Konsole's `.keytab` files.
    KeyTables,
    /// A dialog of its own for the shortcuts.
    ShortcutDialog,
    /// Shells whose prompt Kudari sets up.
    ShellIntegration,
    /// Light or dark by a setting of Kudari, where there are no themes.
    ColorScheme,
    /// A window that other windows can cover while it stays open.
    KeepAbove,
    /// Starting with the session.
    Autostart,
    /// A primary selection apart from the clipboard, which takes selected text and pastes it
    /// with the middle button.
    PrimarySelection,
    /// An icon in the system tray.
    Tray,
    /// Blurs what shines through the window.
    Blur,
    /// A shortcut that works from anywhere, which Kudari can choose.
    GlobalShortcut,
    /// A place for the window that Kudari chooses, at the top of a screen. Elsewhere the
    /// desktop puts it where it likes.
    Placement,
    /// Terminals drawn on the graphics card or with the processor, as the user likes.
    Renderer,
    /// Fonts with their full hinting, or with little of it.
    Hinting,
}

impl Feature {
    /// Every feature.
    pub const ALL: [Self; 14] = [
        Self::Skins,
        Self::KeyTables,
        Self::ShortcutDialog,
        Self::ShellIntegration,
        Self::ColorScheme,
        Self::KeepAbove,
        Self::Autostart,
        Self::PrimarySelection,
        Self::Tray,
        Self::Blur,
        Self::GlobalShortcut,
        Self::Placement,
        Self::Renderer,
        Self::Hinting,
    ];

    /// Its name on the settings pages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Skins => "skins",
            Self::KeyTables => "key-tables",
            Self::ShortcutDialog => "shortcut-dialog",
            Self::ShellIntegration => "shell-integration",
            Self::ColorScheme => "color-scheme",
            Self::KeepAbove => "keep-above",
            Self::Autostart => "autostart",
            Self::PrimarySelection => "primary-selection",
            Self::Tray => "tray",
            Self::Blur => "blur",
            Self::GlobalShortcut => "global-shortcut",
            Self::Placement => "placement",
            Self::Renderer => "renderer",
            Self::Hinting => "hinting",
        }
    }

    /// The feature that [`Self::name`] calls so.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|feature| feature.name() == name)
    }
}

/// Which parts of the settings mean something on this desktop.
pub trait Features {
    /// Whether the desktop has `feature`, so that the settings show what belongs to it.
    fn supports(&self, _feature: Feature) -> bool {
        false
    }
}

/// Everything a front end provides.
pub trait Services:
    Clipboard + Notifications + Desktop + Themes + Screens + Window + GlobalShortcut + Startup + Features
{
}

impl<T: Clipboard + Notifications + Desktop + Themes + Screens + Window + GlobalShortcut + Startup + Features> Services
    for T
{
}

/// The screen for the window and its free area.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkArea {
    pub output: String,
    pub width: i32,
    pub height: i32,
}

/// `MainWindow::getScreen` and `getDesktopGeometry`: the screen of the `Screen` setting,
/// counted from 1, or with 0 the one under the pointer, else the one with the active window.
/// With a single screen, that one, without asking where the pointer is: that takes a script in
/// `KWin` and a wait for its answer.
#[must_use]
pub fn work_area(screens: &dyn Screens, screen: i32) -> WorkArea {
    let names = screens.outputs();
    let configured = usize::try_from(screen - 1).ok().and_then(|index| names.get(index));
    let only = match names.as_slice() {
        [only] => Some(only),
        _ => None,
    };
    let output = configured
        .or(only)
        .cloned()
        .or_else(|| screens.pointer_output().filter(|output| names.contains(output)))
        .unwrap_or_else(|| screens.active_output());
    let (width, height) = screens
        .work_area(&output)
        .filter(|&(width, height)| width > 0 && height > 0)
        .unwrap_or_default();
    WorkArea { output, width, height }
}

/// A screen in the coordinates of the desktop: x, y, width and height.
pub type ScreenRect = [i32; 4];

/// Whether a window from `left` to `right` that slides in from the top edge of `target`
/// would pass over another of `screens` on its way: one that lies above `target` and
/// overlaps the window from side to side. Screens with another scale may not meet exactly
/// in the coordinates of Qt, so a gap of a few pixels still counts as touching.
#[must_use]
pub fn slides_into_another_screen(target: ScreenRect, left: i32, right: i32, screens: &[ScreenRect]) -> bool {
    const TOUCHING: i32 = 4;
    let [_, top, _, _] = target;
    screens
        .iter()
        .filter(|screen| **screen != target)
        .any(|&[x, y, width, height]| {
            let bottom = y + height;
            y < top && bottom >= top - TOUCHING && x < right && x + width > left
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop with only what is a must.
    #[derive(Default)]
    struct Bare(std::cell::RefCell<Vec<String>>);

    impl Clipboard for Bare {
        fn copy(&self, text: &str, target: Selection) {
            self.0.borrow_mut().push(format!("{target:?} {text}"));
        }

        fn paste(&self, _: Selection) -> String {
            String::new()
        }
    }

    impl Desktop for Bare {
        fn open_url(&self, url: &str) {
            self.0.borrow_mut().push(url.to_string());
        }
    }

    impl Notifications for Bare {}
    impl Themes for Bare {}
    impl Screens for Bare {}
    impl Window for Bare {}
    impl GlobalShortcut for Bare {}
    impl Startup for Bare {}
    impl Features for Bare {}

    #[test]
    fn a_desktop_with_only_what_is_a_must_gets_by() {
        let bare = Bare::default();
        let services: &dyn Services = &bare;
        // Formatted text arrives as plain text, and a search is an address like any other.
        services.copy_rich("bold", "<b>bold</b>");
        services.web_search("a b", "https://example.org/?q=%s");
        services.web_search("a b", "");
        assert_eq!(*bare.0.borrow(), ["Clipboard bold", "https://example.org/?q=a%20b"]);
        // The window shows what nobody notifies of, and the desktop puts it where it likes.
        assert!(!services.notify("bell", "Ding"));
        assert_eq!(work_area(services, 1), WorkArea::default());
        assert!(services.palette(None).is_none() && services.installed().is_empty());
        // Nothing holds a shortcut or starts Kudari, and the settings do not offer it.
        assert!(services.toggle().is_empty() && !services.set_toggle("F12") && services.foreign_toggle().is_empty());
        assert!(!services.autostart() && !services.set_autostart(true) && services.autostart_note().is_empty());
        assert!(Feature::ALL.into_iter().all(|feature| !services.supports(feature)));
        // None of these may fail.
        services.slide();
        services.set_blur(true);
        services.set_color_scheme("dark");
        services.set_tray_visible(true);
        services.place("", true, 0, false);
    }

    #[test]
    fn features_go_by_their_names() {
        for feature in Feature::ALL {
            assert_eq!(Feature::from_name(feature.name()), Some(feature));
        }
        assert_eq!(Feature::from_name("skin"), None);
    }

    #[test]
    fn only_a_screen_right_above_the_window_is_in_its_way() {
        let laptop = [0, 1080, 1920, 1080];
        let monitor = [0, 0, 2560, 1080];
        // The monitor above the laptop, where the window is.
        assert!(slides_into_another_screen(laptop, 0, 1700, &[monitor, laptop]));
        // Side by side, or above only where the window is not.
        assert!(!slides_into_another_screen(
            laptop,
            0,
            1700,
            &[[1920, 0, 1920, 1080], laptop]
        ));
        assert!(!slides_into_another_screen(
            laptop,
            0,
            900,
            &[[1000, 0, 1920, 1080], laptop]
        ));
        // A scaled screen that meets the target a pixel short.
        assert!(slides_into_another_screen(
            laptop,
            0,
            1700,
            &[[0, 0, 1707, 1078], laptop]
        ));
        // The window on the upper screen: the lower one is not in the way, nor itself alone.
        assert!(!slides_into_another_screen(monitor, 0, 1700, &[monitor, laptop]));
        assert!(!slides_into_another_screen(laptop, 0, 1700, &[laptop]));
    }

    struct Desk {
        outputs: Vec<String>,
        pointer: Option<String>,
        asked: std::cell::Cell<usize>,
    }

    impl Screens for Desk {
        fn outputs(&self) -> Vec<String> {
            self.outputs.clone()
        }

        fn pointer_output(&self) -> Option<String> {
            self.asked.set(self.asked.get() + 1);
            self.pointer.clone()
        }

        fn active_output(&self) -> String {
            "active".into()
        }

        fn work_area(&self, output: &str) -> Option<(i32, i32)> {
            match output {
                "DP-1" => Some((1920, 1050)),
                "HDMI-1" => Some((0, 0)),
                _ => None,
            }
        }
    }

    fn desk(pointer: Option<&str>) -> Desk {
        Desk {
            outputs: vec!["DP-1".into(), "HDMI-1".into()],
            pointer: pointer.map(str::to_string),
            asked: std::cell::Cell::new(0),
        }
    }

    #[test]
    fn a_single_screen_is_taken_without_asking_for_the_pointer() {
        let single = Desk {
            outputs: vec!["DP-1".into()],
            ..desk(Some("HDMI-1"))
        };
        assert_eq!(work_area(&single, 0).output, "DP-1");
        assert_eq!(single.asked.get(), 0);
        // A setting for a screen that is not there leaves the one there is.
        assert_eq!(work_area(&single, 2).output, "DP-1");
        assert_eq!(single.asked.get(), 0);
        // With two, the pointer decides.
        let two = desk(Some("HDMI-1"));
        assert_eq!(work_area(&two, 0).output, "HDMI-1");
        assert_eq!(two.asked.get(), 1);
    }

    #[test]
    fn a_configured_screen_wins() {
        let area = work_area(&desk(Some("HDMI-1")), 1);
        assert_eq!(
            area,
            WorkArea {
                output: "DP-1".into(),
                width: 1920,
                height: 1050
            }
        );
    }

    #[test]
    fn without_a_setting_the_window_follows_the_pointer() {
        assert_eq!(work_area(&desk(Some("DP-1")), 0).output, "DP-1");
        assert_eq!(work_area(&desk(Some("DP-1")), 3).output, "DP-1");
    }

    #[test]
    fn an_unknown_pointer_screen_falls_back_to_the_active_one() {
        assert_eq!(work_area(&desk(Some("gone")), 0).output, "active");
        assert_eq!(work_area(&desk(None), 0).output, "active");
    }

    #[test]
    fn an_empty_or_unknown_area_has_no_size() {
        assert_eq!(
            work_area(&desk(Some("HDMI-1")), 0),
            WorkArea {
                output: "HDMI-1".into(),
                width: 0,
                height: 0
            }
        );
        assert_eq!(work_area(&desk(None), 0).width, 0);
    }
}
