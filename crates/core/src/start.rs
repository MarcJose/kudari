// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The ways to start an interface that is a program of its own, on Linux. One that runs already
//! hears how it was started again.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// A session can start Kudari twice at the login: by its own entry, and by that of the interface
/// with Qt, which passes on to this one. That long, it is not the user who wants the window.
const LOGIN: Duration = Duration::from_secs(10);

/// The interfaces made for one desktop, by its name in `XDG_CURRENT_DESKTOP`, with their programs.
const MADE_FOR: [(&str, &str); 2] = [("COSMIC", "kudari-cosmic"), ("GNOME", "kudari-gnome")];

/// How Kudari was started: by one of these arguments, or without.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start(Option<String>);

impl Start {
    /// From the menu of the programs: with the window.
    pub const OPEN: &str = "open";
    /// With the session, which leaves a window alone that is there.
    pub const SESSION: &str = "session";
    /// The interface with Qt was started, but this one is made for the desktop.
    pub const PASSED_ON: &str = "passed-on";

    /// Of an argument that it does not know, nothing is left.
    #[must_use]
    pub fn new(argument: Option<String>) -> Self {
        Self(argument.filter(|known| [Self::OPEN, Self::SESSION, Self::PASSED_ON].contains(&known.as_str())))
    }

    #[must_use]
    pub fn argument(&self) -> Option<&String> {
        self.0.as_ref()
    }

    fn is(&self, argument: &str) -> bool {
        self.0.as_deref() == Some(argument)
    }

    /// Whether the first start opens the window.
    #[must_use]
    pub fn opens(&self) -> bool {
        self.is(Self::OPEN)
    }

    /// Whether it opens or closes the window of a Kudari that has run for this time.
    #[must_use]
    pub fn toggles(&self, runs: Duration) -> bool {
        !(self.is(Self::SESSION) || self.is(Self::PASSED_ON) && runs < LOGIN)
    }
}

/// The Kudari made for this desktop, if it is installed beside `program`. `desktops` is what
/// `XDG_CURRENT_DESKTOP` says.
#[must_use]
pub fn made_for(desktops: &str, program: &Path) -> Option<PathBuf> {
    let (_, name) = MADE_FOR
        .iter()
        .find(|(known, _)| desktops.split(':').any(|desktop| desktop == *known))?;
    Some(program.with_file_name(name)).filter(|other| other.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_user_opens_or_closes_the_window() {
        let toggles = |argument: Option<&str>, seconds| {
            Start::new(argument.map(str::to_owned)).toggles(Duration::from_secs(seconds))
        };
        assert!(toggles(None, 0) && toggles(Some(Start::OPEN), 0) && toggles(Some("--unknown"), 0));
        assert!(!toggles(Some(Start::SESSION), 0) && !toggles(Some(Start::SESSION), 3600));
        assert!(!toggles(Some(Start::PASSED_ON), 1), "twice at the login");
        assert!(
            toggles(Some(Start::PASSED_ON), 60),
            "by a shortcut for the interface with Qt"
        );
    }

    #[test]
    fn the_first_start_opens_the_window_only_from_the_menu() {
        let opens = |argument: Option<&str>| Start::new(argument.map(str::to_owned)).opens();
        assert!(opens(Some(Start::OPEN)));
        for argument in [None, Some(Start::SESSION), Some(Start::PASSED_ON), Some("--unknown")] {
            assert!(!opens(argument), "{argument:?}");
        }
        assert_eq!(Start::new(Some("--unknown".into())).argument(), None);
    }

    #[test]
    fn another_kudari_takes_over_only_on_its_desktop() {
        let folder = std::env::temp_dir().join(format!("kudari-made-for-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("kudari");
        for (desktop, name, variants) in [
            ("COSMIC", "kudari-cosmic", ["COSMIC", "pop:COSMIC"]),
            ("GNOME", "kudari-gnome", ["GNOME-Classic:GNOME", "ubuntu:GNOME"]),
        ] {
            let other = folder.join(name);
            assert_eq!(made_for(desktop, &program), None, "it is not installed");
            std::fs::write(&other, "").unwrap();
            for variant in variants {
                assert_eq!(made_for(variant, &program), Some(other.clone()), "{variant}");
            }
        }
        for desktop in ["", "KDE", "sway", "COSMICAL", "GNOME-Flashback"] {
            assert_eq!(made_for(desktop, &program), None, "{desktop}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
