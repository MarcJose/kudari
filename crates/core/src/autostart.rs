// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Starting Kudari with the session, by an autostart entry of the XDG specification, which every
//! desktop on Linux reads. Plasma shows and switches it as well, under System Settings → Autostart.
//!
//! The entry itself is the setting: Kudari reads it each time, so that a switch shows what
//! the system does, also after a change elsewhere.

use std::io;
use std::path::{Path, PathBuf};

/// What the entry of a program has of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its name without `.desktop`, which the icon has as well.
    pub id: &'static str,
    /// What the program is started with.
    pub argument: Option<&'static str>,
    /// The only desktop that starts it, by its name in `XDG_CURRENT_DESKTOP`; all do without.
    pub desktop: Option<&'static str>,
}

/// An entry by its name, that of a desktop file, in the folders of the autostart entries: the
/// user's own, and those of the system, which an entry of the user of the same name overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct Autostart {
    entry: Entry,
    home: PathBuf,
    system: Vec<PathBuf>,
}

impl Autostart {
    /// The entry in the folder of the user, and those of the system in the order in which they
    /// count.
    #[must_use]
    pub fn new(entry: Entry, config_home: &Path, config_dirs: Vec<PathBuf>) -> Self {
        Self {
            entry,
            home: config_home.join("autostart"),
            system: config_dirs
                .into_iter()
                .map(|directory| directory.join("autostart"))
                .collect(),
        }
    }

    /// The folders that `XDG_CONFIG_HOME` and `XDG_CONFIG_DIRS` name, or their defaults.
    #[must_use]
    pub fn from_env(entry: Entry) -> Option<Self> {
        let home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        let dirs = std::env::var_os("XDG_CONFIG_DIRS")
            .filter(|dirs| !dirs.is_empty())
            .map_or_else(
                || vec![PathBuf::from("/etc/xdg")],
                |dirs| std::env::split_paths(&dirs).collect(),
            );
        Some(Self::new(entry, &home, dirs))
    }

    fn name(&self) -> String {
        format!("{}.desktop", self.entry.id)
    }

    fn own(&self) -> PathBuf {
        self.home.join(self.name())
    }

    fn of_system(&self) -> Option<String> {
        let name = self.name();
        self.system
            .iter()
            .find_map(|directory| std::fs::read_to_string(directory.join(&name)).ok())
    }

    /// Whether the session starts Kudari: by an entry of the user, else of the system, that
    /// is not hidden, which is how the specification and Plasma switch one off.
    #[must_use]
    pub fn enabled(&self) -> bool {
        match std::fs::read_to_string(self.own()) {
            Ok(entry) => !hidden(&entry),
            Err(_) => self.of_system().is_some_and(|entry| !hidden(&entry)),
        }
    }

    /// Lets the session start `program`, or no longer. Off, an entry of the system is hidden
    /// by one of the user; else the user's entry goes.
    ///
    /// # Errors
    ///
    /// If the entry cannot be written or removed, or no entry can name the program.
    pub fn set(&self, enabled: bool, program: &Path) -> io::Result<()> {
        if enabled {
            return write(&self.own(), &self.entry.text(program)?);
        }
        if self.of_system().is_some_and(|entry| !hidden(&entry)) {
            return write(
                &self.own(),
                "[Desktop Entry]\nType=Application\nName=Kudari\nHidden=true\n",
            );
        }
        match std::fs::remove_file(self.own()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Whether the session starts Kudari by this entry.
#[must_use]
pub fn is_on(entry: Entry) -> bool {
    Autostart::from_env(entry).is_some_and(|autostart| autostart.enabled())
}

/// Lets the session start the program that runs now, or no longer, by this entry.
/// False if that failed.
#[must_use]
pub fn switch(entry: Entry, enabled: bool) -> bool {
    let done = Autostart::from_env(entry)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no folder for the settings"))
        .and_then(|autostart| autostart.set(enabled, &current_program()?));
    if let Err(error) = &done {
        eprintln!("kudari: the autostart entry could not be changed: {error}");
    }
    done.is_ok()
}

/// The program that runs now, which the session is to start. Linux marks the path of one
/// replaced on the disk, as by an update, with " (deleted)"; the new one is meant.
///
/// # Errors
///
/// If the system does not tell the program.
pub fn current_program() -> io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    Ok(program
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
        .map_or(program.clone(), PathBuf::from))
}

/// Writes the entry whole or not at all.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory)?;
    let name = path.file_name().unwrap_or_default().display();
    let temporary = directory.join(format!(".{name}.new"));
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// Whether the group `[Desktop Entry]` has `Hidden=true`.
fn hidden(entry: &str) -> bool {
    let mut in_group = false;
    for line in entry.lines().map(str::trim) {
        if line.starts_with('[') {
            in_group = line == "[Desktop Entry]";
        } else if in_group
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "Hidden"
        {
            return value.trim() == "true";
        }
    }
    false
}

impl Entry {
    /// The entry that starts `program`. It starts the program itself rather than through D-Bus
    /// as the desktop file does: an activation shows the window, a start leaves it hidden.
    fn text(&self, program: &Path) -> io::Result<String> {
        // The name in every language, as the desktop file has it.
        let names: String = include_str!("../../../data/io.github.marcjose.kudari.desktop.in")
            .lines()
            .filter(|line| line.starts_with("GenericName"))
            .flat_map(|line| [line, "\n"])
            .collect();
        let argument = self
            .argument
            .map_or_else(String::new, |argument| format!(" {argument}"));
        let only = self
            .desktop
            .map_or_else(String::new, |name| format!("OnlyShowIn={name};\n"));
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName=Kudari\n{names}\
             Exec={}{argument}\nIcon={}\nTerminal=false\nStartupNotify=false\n{only}",
            exec_argument(program)?,
            self.id
        ))
    }
}

/// The path as the key `Exec` takes it: quoted if it holds a reserved character, with `"`,
/// `` ` ``, `$` and `\` escaped inside the quotes, then `\` escaped once more as in any value,
/// and `%` doubled. A line break cannot be in a value.
fn exec_argument(program: &Path) -> io::Result<String> {
    let path = program
        .to_str()
        .filter(|path| !path.contains(['\n', '\r']))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path of the program cannot start it"))?;
    let reserved = |c: char| " \t\"'\\><~|&;$*?#()`".contains(c);
    let argument = if path.contains(reserved) {
        let mut quoted = String::from("\"");
        for c in path.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted.push('"');
        quoted.replace('\\', "\\\\")
    } else {
        path.to_string()
    };
    Ok(argument.replace('%', "%%"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "io.github.marcjose.kudari.desktop";
    const ENTRY: Entry = Entry {
        id: "io.github.marcjose.kudari",
        argument: None,
        desktop: None,
    };

    struct Folders(PathBuf);

    impl Folders {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("kudari-autostart-{}-{index}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            Self(root)
        }

        fn autostart(&self) -> Autostart {
            Autostart::new(ENTRY, &self.0.join("home"), vec![self.0.join("system")])
        }

        fn own(&self) -> Option<String> {
            std::fs::read_to_string(self.0.join("home/autostart").join(NAME)).ok()
        }

        fn system_entry(&self, text: &str) {
            let directory = self.0.join("system/autostart");
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(NAME), text).unwrap();
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn switching_on_and_off_writes_and_removes_the_entry() {
        let folders = Folders::new();
        let autostart = folders.autostart();
        assert!(!autostart.enabled());
        autostart.set(true, Path::new("/usr/bin/kudari")).unwrap();
        assert!(autostart.enabled());
        let entry = folders.own().unwrap();
        assert!(entry.contains("\nExec=/usr/bin/kudari\n"), "{entry}");
        assert!(entry.contains("\nIcon=io.github.marcjose.kudari\n"), "{entry}");
        assert!(
            !entry.contains("DBusActivatable") && !entry.contains("OnlyShowIn"),
            "{entry}"
        );
        autostart.set(false, Path::new("/usr/bin/kudari")).unwrap();
        assert!(!autostart.enabled());
        assert_eq!(folders.own(), None);
        // Off twice is no error.
        autostart.set(false, Path::new("/usr/bin/kudari")).unwrap();
    }

    #[test]
    fn each_name_is_an_entry_of_its_own() {
        let folders = Folders::new();
        let entry = Entry {
            id: "another",
            argument: Some("session"),
            desktop: Some("COSMIC"),
        };
        let other = Autostart::new(entry, &folders.0.join("home"), Vec::new());
        other.set(true, Path::new("/usr/bin/another")).unwrap();
        let text = std::fs::read_to_string(folders.0.join("home/autostart/another.desktop")).unwrap();
        for line in ["Exec=/usr/bin/another session", "Icon=another", "OnlyShowIn=COSMIC;"] {
            assert!(text.lines().any(|known| known == line), "{line}: {text}");
        }
        assert!(other.enabled() && !folders.autostart().enabled());
        folders.autostart().set(true, Path::new("/usr/bin/kudari")).unwrap();
        other.set(false, Path::new("/usr/bin/another")).unwrap();
        assert!(!other.enabled() && folders.autostart().enabled());
        // Nothing half written stays behind.
        assert_eq!(std::fs::read_dir(folders.0.join("home/autostart")).unwrap().count(), 1);
    }

    #[test]
    fn an_entry_switched_off_elsewhere_counts_as_off() {
        let folders = Folders::new();
        let autostart = folders.autostart();
        autostart.set(true, Path::new("/usr/bin/kudari")).unwrap();
        // Plasma's settings switch one off with Hidden=true.
        let entry = folders
            .own()
            .unwrap()
            .replace("Terminal=false\n", "Terminal=false\nHidden=true\n");
        std::fs::write(folders.0.join("home/autostart").join(NAME), entry).unwrap();
        assert!(!autostart.enabled());
        // Hidden in another group does not count.
        std::fs::write(
            folders.0.join("home/autostart").join(NAME),
            "[Desktop Entry]\nExec=kudari\n[Desktop Action other]\nHidden=true\n",
        )
        .unwrap();
        assert!(autostart.enabled());
    }

    #[test]
    fn an_entry_of_the_system_is_hidden_rather_than_left() {
        let folders = Folders::new();
        let autostart = folders.autostart();
        folders.system_entry("[Desktop Entry]\nExec=kudari\n");
        assert!(autostart.enabled());
        autostart.set(false, Path::new("/usr/bin/kudari")).unwrap();
        assert!(!autostart.enabled());
        assert!(folders.own().unwrap().contains("Hidden=true"));
        autostart.set(true, Path::new("/usr/bin/kudari")).unwrap();
        assert!(autostart.enabled());
        // A hidden entry of the system is off, and switching off leaves nothing behind.
        let folders = Folders::new();
        let autostart = folders.autostart();
        folders.system_entry("[Desktop Entry]\nHidden=true\n");
        assert!(!autostart.enabled());
        autostart.set(false, Path::new("/usr/bin/kudari")).unwrap();
        assert_eq!(folders.own(), None);
    }

    #[test]
    fn paths_with_reserved_characters_are_quoted() {
        let exec = |path: &str| exec_argument(Path::new(path)).unwrap();
        assert_eq!(exec("/usr/bin/kudari"), "/usr/bin/kudari");
        assert_eq!(exec("/opt/my apps/kudari"), "\"/opt/my apps/kudari\"");
        assert_eq!(exec("/opt/a$b/kudari"), "\"/opt/a\\\\$b/kudari\"");
        assert_eq!(exec("/opt/100%/kudari"), "/opt/100%%/kudari");
        assert!(exec_argument(Path::new("/opt/a\nb/kudari")).is_err());
    }
}
