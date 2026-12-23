// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! How the configuration of a desktop names Kudari, for a key that starts it again.

use std::ffi::OsStr;
use std::path::Path;

use crate::autostart::current_program;
use crate::command::{Quoting, quote_path};

/// The program by its name if the shell finds it by that, else by its path.
pub struct Starter(pub String);

impl Starter {
    /// The program that runs now.
    #[must_use]
    pub fn current() -> Self {
        let program = current_program().unwrap_or_default();
        Self::new(&program, &std::env::var_os("PATH").unwrap_or_default())
    }

    fn new(program: &Path, path: &OsStr) -> Self {
        let Some(name) = program.file_name() else {
            return Self("kudari".to_owned());
        };
        let first = std::env::split_paths(path)
            .map(|folder| folder.join(name))
            .find(|it| it.is_file());
        let same = first.is_some_and(|first| first.canonicalize().ok() == program.canonicalize().ok());
        Self(if same {
            name.display().to_string()
        } else {
            program.display().to_string()
        })
    }

    /// As a word for `sh`.
    #[must_use]
    pub fn word(&self) -> String {
        let plain = |character: char| character.is_alphanumeric() || "/._+-@".contains(character);
        if self.0.chars().all(plain) {
            return self.0.clone();
        }
        quote_path(&self.0, Quoting::Posix).unwrap_or_else(|| "kudari".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A folder that goes with the test.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_configuration_names_kudari_as_a_shell_finds_it() {
        let folder = Folder(std::env::temp_dir().join(format!("kudari-starter-{}", std::process::id())));
        let (near, far) = (folder.0.join("near"), folder.0.join("far it's"));
        for folder in [&near, &far] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("kudari"), "").unwrap();
        }
        let path = std::env::join_paths([&folder.0, &near, &far]).unwrap();
        assert_eq!(Starter::new(&near.join("kudari"), &path).word(), "kudari");
        // Another Kudari comes first there, or none at all.
        let program = far.join("kudari");
        let quoted = format!("'{}/far it'\\''s/kudari'", folder.0.display());
        assert_eq!(Starter::new(&program, &path).word(), quoted);
        assert_eq!(Starter::new(&program, OsStr::new("")).word(), quoted);
        let program = near.join("kudari");
        assert_eq!(
            Starter::new(&program, OsStr::new("")).word(),
            program.display().to_string()
        );
        assert_eq!(Starter::new(Path::new(""), OsStr::new("")).word(), "kudari");
    }
}
