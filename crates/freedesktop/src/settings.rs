// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings of an interface apart from the one with Qt.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kudari_core::ini::IniFile;

/// Opens the settings of the program `name`, apart from those of the interface with Qt: both can
/// be installed, and each one keeps its file in memory while it runs.
#[must_use]
pub fn open(name: &str) -> IniFile {
    let folder = folder();
    let file = file(folder.as_deref(), name);
    if let Some(folder) = folder
        && let Err(error) = adopt(&folder.join("kudarirc"), &file)
    {
        eprintln!("kudari: the settings of the interface with Qt could not be read: {error}");
    }
    // Changes close together, as of a slider, go to the file together.
    IniFile::open(&file).with_delay(Duration::from_millis(400))
}

/// The folder of the user for the settings of all programs.
#[must_use]
pub fn folder() -> Option<PathBuf> {
    config_folder(std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir())
}

/// Where the settings are. They name the program that a terminal runs, so without a directory of
/// the user they stay in memory: a shared one, as for temporary files, could hold those of others.
fn file(folder: Option<&Path>, name: &str) -> PathBuf {
    // No directory, so nothing is read or written below it.
    let folder = folder.unwrap_or(Path::new("/dev/null"));
    folder.join(name).join("kudari.ini")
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

/// The folder that these name. The home directory comes from the user database where
/// `HOME` is missing.
fn config_folder(config: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    let absolute = |folder: &PathBuf| folder.is_absolute();
    let folder = config.map(PathBuf::from).filter(absolute);
    folder.or_else(|| home.filter(absolute).map(|home| home.join(".config")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a test")]
mod tests {
    use kudari_core::settings::{Settings, Store};

    use super::*;

    const NAME: &str = "kudari-test";

    #[test]
    fn settings_are_only_in_a_directory_of_the_user() {
        let of = |config: Option<&str>, home: Option<&str>| {
            file(
                config_folder(config.map(Into::into), home.map(Into::into)).as_deref(),
                NAME,
            )
        };
        let name = "kudari-test/kudari.ini";
        assert_eq!(of(Some("/config"), Some("/home/me")), Path::new("/config").join(name));
        let usual = Path::new("/home/me/.config").join(name);
        assert_eq!(of(None, Some("/home/me")), usual);
        assert_eq!(of(Some("config"), Some("/home/me")), usual, "relative to nothing");
        assert_eq!(of(Some(""), Some("/home/me")), usual);
        // Without one, they work all the same, but reach no file.
        for home in [None, Some(""), Some("here")] {
            let file = of(None, home);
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
        let folder = std::env::temp_dir().join(format!("kudari-settings-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (other, file) = (folder.join("kudarirc"), file(Some(&folder), NAME));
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
}
