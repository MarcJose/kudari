// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari asks the desktop it runs on about its screens, which no protocol of Wayland
//! tells, and how the user gives it a key there. Each desktop answers in its own way and has a file of its own here; a new one needs
//! only that and a line in [`running`].

mod hyprland;
mod kwin;
mod niri;
mod sway;

use std::ffi::OsStr;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use kudari_core::autostart::current_program;
use kudari_core::command::{Quoting, quote_path};
use serde_json::Value;

use crate::kde;
use crate::services::KeyLine;

/// Longer answers than any number of screens and windows takes.
const LONGEST: usize = 4 << 20;
/// The window waits for the answers, which come at once from a desktop that runs.
const PATIENCE: Duration = Duration::from_millis(500);

pub trait Compositor: Send + Sync {
    /// The screen under the mouse pointer, where that differs from the one in use.
    fn pointer_output(&self) -> Option<String> {
        None
    }
    /// The screen in use, on which the desktop would open a new window.
    fn active_output(&self) -> Option<String>;
    /// The size of the area that panels leave free on a screen.
    fn work_area(&self, _output: &str) -> Option<(i32, i32)> {
        None
    }
    /// Places the window itself, at the top of `output` and `left` from its left edge, where
    /// the layer shell does not do. Gives the id with which the window has to open for that.
    fn place(&self, _output: &str, _left: i32) -> Option<String> {
        None
    }
    /// The window that this desktop places opened a moment ago. Gives its id for the next time
    /// if that changes.
    fn opened(&self) -> Option<String> {
        None
    }
    /// The line for the configuration of the desktop that gives `program` the key F12.
    fn key_line(&self, _program: &Starter) -> Option<KeyLine> {
        None
    }
}

/// How a configuration names Kudari: by its name if the shell finds it by that, else by its path.
pub struct Starter(String);

impl Starter {
    pub fn of_kudari() -> Self {
        let program = current_program().unwrap_or_default();
        Self::new(&program, &std::env::var_os("PATH").unwrap_or_default())
    }

    fn new(program: &Path, path: &OsStr) -> Self {
        let first = std::env::split_paths(path)
            .map(|folder| folder.join("kudari"))
            .find(|it| it.is_file());
        let same = first.is_some_and(|first| first.canonicalize().ok() == program.canonicalize().ok());
        Self(if same || program.as_os_str().is_empty() {
            "kudari".to_owned()
        } else {
            program.display().to_string()
        })
    }

    /// As a word for `sh`.
    fn word(&self) -> String {
        let plain = |character: char| character.is_alphanumeric() || "/._+-@".contains(character);
        if self.0.chars().all(plain) {
            return self.0.clone();
        }
        quote_path(&self.0, Quoting::Posix).unwrap_or_else(|| "kudari".to_owned())
    }
}

/// `text` as a string of Lua and KDL, which both have the escapes of C.
fn string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A file in the folder for settings, with `~` for the home directory.
fn config_file(name: &str) -> String {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .unwrap_or_else(|| PathBuf::from("~/.config"));
    shown(&folder.join(name))
}

fn shown(file: &Path) -> String {
    match kudari_core::process::home().and_then(|home| file.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => file.display().to_string(),
    }
}

/// The desktop that Kudari runs on, or nothing if it does not know that one. The layer shell
/// then opens the window on the screen in use.
pub fn running() -> Option<&'static dyn Compositor> {
    static RUNNING: OnceLock<Option<Box<dyn Compositor>>> = OnceLock::new();
    RUNNING
        .get_or_init(|| {
            if kde::rk_is_kwin() {
                return Some(Box::new(kwin::KWin));
            }
            let directory = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
            let display = directory.join(std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into()));
            if let Some(socket) = socket(&display, sway::socket()) {
                return Some(Box::new(sway::Sway::at(socket)));
            }
            if let Some(socket) = socket(&display, hyprland::socket(&directory)) {
                return Some(Box::new(hyprland::Hyprland(socket)));
            }
            let socket = socket(&display, niri::socket())?;
            Some(Box::new(niri::Niri(socket)))
        })
        .as_deref()
}

/// The socket of a desktop, if the same process listens at that of Wayland. Another desktop in
/// a window of the first passes the address of the one outside on to its programs.
fn socket(display: &Path, socket: Option<PathBuf>) -> Option<PathBuf> {
    let process = |path: &Path| kudari_core::pipe::peer_process(&UnixStream::connect(path).ok()?);
    socket.filter(|socket| process(socket).is_some_and(|it| process(display) == Some(it)))
}

fn connect(socket: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    Ok(stream)
}

/// The screen in a list that has the focus.
fn focused(outputs: &Value) -> Option<&Value> {
    let focused = |output: &&Value| output.get("focused").and_then(Value::as_bool) == Some(true);
    outputs.as_array()?.iter().find(focused)
}

fn name(output: &Value) -> Option<String> {
    output.get("name")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::thread::JoinHandle;

    use super::*;

    /// A folder that goes with the test.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("kudari-desktop-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A desktop that gives each of `answers` once and closes the connection, and what it was
    /// asked.
    pub fn desktop(folder: &Folder, answers: &[&str]) -> (PathBuf, JoinHandle<Vec<String>>) {
        let socket = folder.0.join("desktop");
        let listener = UnixListener::bind(&socket).unwrap();
        let answers: Vec<String> = answers.iter().map(ToString::to_string).collect();
        let heard = std::thread::spawn(move || {
            let answer = |answer: String| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut question = vec![0; 1024];
                let length = stream.read(&mut question).unwrap();
                stream.write_all(answer.as_bytes()).unwrap();
                String::from_utf8(question[..length].to_vec()).unwrap()
            };
            answers.into_iter().map(answer).collect()
        });
        (socket, heard)
    }

    #[test]
    fn a_configuration_names_kudari_as_a_shell_finds_it() {
        let folder = Folder::new("starter");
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
        assert_eq!(string(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }

    #[test]
    fn a_desktop_in_a_window_of_another_is_not_the_other() {
        let folder = Folder::new("inside");
        let path = folder.0.join("socket");
        let display = folder.0.join("wayland-9");
        let _socket = UnixListener::bind(&path).unwrap();
        let _display = UnixListener::bind(&display).unwrap();
        assert_eq!(
            socket(&display, Some(path.clone())),
            Some(path.clone()),
            "the same process"
        );
        assert_eq!(socket(&display, None), None);
        assert_eq!(socket(&display, Some(folder.0.join("gone"))), None);
        assert_eq!(socket(&folder.0.join("gone"), Some(path.clone())), None);
        assert_eq!(socket(&folder.0.join("gone"), Some(folder.0.join("gone"))), None);
    }
}
