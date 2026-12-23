// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The extension of Kudari for GNOME Shell, in the folder `extension`: it places the window and takes
//! the key for it, which GNOME lets no program do. Without it, the window is as any other.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::post::{self, Mail};

const UUID: &str = "kudari@marcjose.github.io";
const NAME: &str = "io.github.marcjose.kudari.Shell";
const PATH: &str = "/io/github/marcjose/kudari/Shell";
/// How long the shell may take to answer, in milliseconds. The window waits for it.
const PATIENCE: i32 = 1000;

/// A place on the desktop: x, y, width and height.
pub type Area = (i32, i32, i32, i32);

/// What the extension last told of the screens.
#[derive(Debug, Default)]
struct Screens {
    /// The free area of each, by name.
    areas: Vec<(String, Area)>,
    /// The one with the pointer.
    current: Option<String>,
}

/// The way to the extension.
#[derive(Default)]
pub struct Shell {
    bus: Option<gio::DBusConnection>,
    /// Hears of changes as long as it is here.
    _changes: Option<gio::SignalSubscription>,
    /// Nothing while the extension is not there.
    screens: RefCell<Option<Screens>>,
}

impl Shell {
    /// Uses the connection of the app: GNOME Shell knows the windows of Kudari by that.
    pub fn new(bus: Option<gio::DBusConnection>) -> Self {
        let changes = bus.as_ref().map(|bus| {
            let changed = || post::send(Mail::Shell);
            let flags = gio::BusNameWatcherFlags::NONE;
            // It watches as long as Kudari runs.
            let _ =
                gio::bus_watch_name_on_connection(bus, NAME, flags, move |_, _, _| changed(), move |_, _| changed());
            let (name, path) = (Some(NAME), Some(PATH));
            let flags = gio::DBusSignalFlags::NONE;
            bus.subscribe_to_signal(name, name, Some("Changed"), path, None, flags, move |_| changed())
        });
        Self {
            bus,
            _changes: changes,
            screens: RefCell::default(),
        }
    }

    fn call<T: glib::variant::FromVariant>(&self, method: &str, arguments: &glib::Variant) -> Option<T> {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        let answer = self.bus.as_ref()?.call_sync(
            Some(NAME),
            PATH,
            NAME,
            method,
            Some(arguments),
            None,
            flags,
            PATIENCE,
            gio::Cancellable::NONE,
        );
        answer.ok()?.get()
    }

    /// Asks for the screens anew. Those are their names.
    pub fn look(&self, names: Vec<String>) {
        let answer = self.call("Areas", &(&names,).to_variant());
        *self.screens.borrow_mut() = answer.map(|(areas, current): (Vec<Area>, i32)| Screens {
            current: usize::try_from(current)
                .ok()
                .and_then(|current| names.get(current).cloned()),
            areas: names.into_iter().zip(areas).collect(),
        });
    }

    /// Whether the extension is there.
    pub fn is_there(&self) -> bool {
        self.screens.borrow().is_some()
    }

    /// The free area of a screen.
    pub fn area(&self, name: &str) -> Option<Area> {
        let screens = self.screens.borrow();
        let found = screens.as_ref()?.areas.iter().find(|(screen, _)| screen == name);
        found
            .map(|(_, area)| *area)
            .filter(|(_, _, width, height)| *width > 0 && *height > 0)
    }

    /// The screen with the pointer.
    pub fn current(&self) -> Option<String> {
        self.screens.borrow().as_ref()?.current.clone()
    }

    /// Where the window belongs, now or once it opens.
    pub fn place(&self, window: &str, area: Area, above: bool) -> bool {
        self.call::<()>("Place", &(window, area, above).to_variant()).is_some()
    }

    /// Gives the open window the keyboard.
    pub fn focus(&self, window: &str) -> bool {
        self.call::<()>("Focus", &(window,).to_variant()).is_some()
    }

    /// The key for the window, as GTK writes it.
    pub fn key(&self) -> Option<String> {
        self.call("Key", &().to_variant()).map(|(key,)| key)
    }

    /// Whether the extension took this key, or none.
    pub fn set_key(&self, key: &str) -> bool {
        self.call("SetKey", &(key,).to_variant()).is_some_and(|(taken,)| taken)
    }

    /// Whether GNOME Shell found the extension as it started. One that came later has to wait for the
    /// next login.
    pub fn is_known(&self) -> bool {
        let answer = self.bus.as_ref().and_then(|bus| {
            let arguments = (UUID,).to_variant();
            let (name, path) = ("org.gnome.Shell.Extensions", "/org/gnome/Shell/Extensions");
            let flags = gio::DBusCallFlags::NONE;
            let none = gio::Cancellable::NONE;
            bus.call_sync(
                Some(name),
                path,
                name,
                "GetExtensionInfo",
                Some(&arguments),
                None,
                flags,
                PATIENCE,
                none,
            )
            .ok()
        });
        answer.is_some_and(|answer| answer.child_value(0).n_children() > 0)
    }
}

/// Whether the extension, which is installed, is on. Nothing for one that
/// is missing, or if the user switched all extensions off, which Kudari leaves at that.
pub fn is_on() -> Option<bool> {
    let folders = std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs());
    let settings = settings().filter(|_| is_installed(folders))?;
    let has = |key| settings.strv(key).iter().any(|name| name == UUID);
    let any = !settings.boolean("disable-user-extensions");
    any.then(|| has("enabled-extensions") && !has("disabled-extensions"))
}

fn is_installed(mut folders: impl Iterator<Item = PathBuf>) -> bool {
    let file = Path::new("gnome-shell/extensions").join(UUID).join("metadata.json");
    folders.any(|folder| folder.join(&file).is_file())
}

/// Those of GNOME Shell, if it is there.
fn settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup("org.gnome.shell", true)?;
    let has = |key| schema.has_key(key);
    let all = has("enabled-extensions") && has("disabled-extensions") && has("disable-user-extensions");
    all.then(|| gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None))
}

/// Turns the extension on, as the program for the extensions of GNOME does it.
pub fn turn_on() {
    let Some(settings) = settings() else {
        return;
    };
    let others = |key| {
        let names = settings.strv(key).into_iter().filter(|name| name != UUID);
        names.map(String::from).collect::<Vec<_>>()
    };
    let mut on = others("enabled-extensions");
    on.push(UUID.to_owned());
    let done = settings
        .set_strv("disabled-extensions", others("disabled-extensions"))
        .and_then(|()| settings.set_strv("enabled-extensions", on));
    if let Err(error) = done {
        eprintln!("kudari: the extension could not be turned on: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXTENSION: &str = include_str!("../extension/extension.js");
    const METADATA: &str = include_str!("../extension/metadata.json");

    #[test]
    fn the_extension_has_the_names_that_kudari_asks_for() {
        assert!(METADATA.contains(&format!(r#""uuid": "{UUID}""#)));
        for (name, text) in [("NAME", NAME), ("PATH", PATH), ("KUDARI", crate::ID)] {
            assert!(EXTENSION.contains(&format!("const {name} = '{text}';")), "{name}");
        }
        for method in ["Areas", "Place", "Focus", "Key", "SetKey"] {
            assert!(EXTENSION.contains(&format!("<method name=\"{method}\">")), "{method}");
        }
    }

    #[test]
    fn an_extension_is_found_in_any_folder_for_data() {
        let base = std::env::temp_dir().join(format!("kudari-extension-{}", std::process::id()));
        let folder = base.join("second/gnome-shell/extensions").join(UUID);
        let folders = || [base.join("first"), base.join("second")].into_iter();
        std::fs::create_dir_all(&folder).unwrap();
        // One that is half there does not count.
        assert!(!is_installed(folders()));
        std::fs::write(folder.join("metadata.json"), METADATA).unwrap();
        assert!(is_installed(folders()));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn without_the_extension_nothing_is_known_of_the_screens() {
        let shell = Shell::default();
        shell.look(vec!["DP-1".into()]);
        assert!(!shell.is_there() && !shell.is_known());
        assert_eq!((shell.area("DP-1"), shell.current(), shell.key()), (None, None, None));
        assert!(!shell.place("/window/1", (0, 0, 1, 1), true) && !shell.focus("/window/1") && !shell.set_key("F12"));
    }

    #[test]
    fn a_screen_that_gnome_does_not_know_has_no_area() {
        let shell = Shell::default();
        *shell.screens.borrow_mut() = Some(Screens {
            areas: vec![("DP-1".into(), (0, 32, 1920, 1048)), ("DP-2".into(), (0, 0, 0, 0))],
            current: Some("DP-1".into()),
        });
        assert!(shell.is_there());
        assert_eq!(shell.area("DP-1"), Some((0, 32, 1920, 1048)));
        assert_eq!((shell.area("DP-2"), shell.area("DP-3")), (None, None));
    }
}
