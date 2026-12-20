// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The place of the window on Sway, which Kudari asks for through the socket of Sway.
//!
//! Sway takes the keyboard away from a layer-shell surface at once, unless the surface keeps it
//! from all other windows for as long as it is open. So the window is a floating one there, at
//! the top of the screen and on every workspace. It gets the keyboard as it opens, and a click
//! elsewhere takes it away, as on other desktops.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;

use super::{Compositor, LONGEST, Starter, config_file, connect, focused, name, shown};
use crate::services::KeyLine;

/// What the ids of the main window start with, which the dialogs and the settings do not have. A
/// number after it tells the place, as a rule of Sway stays until its configuration is read anew.
const WINDOW: &str = "io.github.marcjose.kudari.window.";

/// The settings float as well: as tiles they would lie below the main window.
const DIALOGS: &str = r#"for_window [app_id="^io\.github\.marcjose\.kudari$"] floating enable"#;

const MAGIC: &[u8; 6] = b"i3-ipc";
/// The number of the message and the length of its text, after the magic word.
const HEAD: usize = 8;

#[derive(Clone, Copy)]
enum Ask {
    Run = 0,
    Workspaces = 1,
    Outputs = 3,
    Tree = 4,
    Version = 7,
}

pub struct Sway {
    socket: PathBuf,
    places: Mutex<Places>,
}

/// The places with a rule, whose number is in the id of the window, and the one in use.
#[derive(Default)]
struct Places {
    known: Vec<String>,
    current: String,
}

/// Where Sway says that it listens.
pub fn socket() -> Option<PathBuf> {
    std::env::var_os("SWAYSOCK").map(PathBuf::from)
}

impl Sway {
    pub fn at(socket: PathBuf) -> Self {
        Self {
            socket,
            places: Mutex::default(),
        }
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The answer to a question, or to commands.
    fn ask(&self, what: Ask, text: &str) -> io::Result<Value> {
        let mut stream = connect(&self.socket)?;
        stream.write_all(&message(what, text))?;
        let mut head = [0; MAGIC.len() + HEAD];
        stream.read_exact(&mut head)?;
        let length = length(&head).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no answer of Sway"))?;
        let mut answer = vec![0; length];
        stream.read_exact(&mut answer)?;
        serde_json::from_slice(&answer).map_err(Into::into)
    }

    /// The id for the place in use, for which Sway has a rule from now on.
    fn id(&self, places: &mut Places) -> String {
        let Places { known, current } = places;
        let number = known.iter().position(|place| place == current).unwrap_or(known.len());
        let id = format!("{WINDOW}{number}");
        if number == known.len() {
            let mut rules = rule(&id, current);
            if number == 0 {
                rules = format!("{rules}; {DIALOGS}");
            }
            let taken = self.ask(Ask::Run, &rules);
            if taken.is_ok_and(|answer| answer.pointer("/0/success") == Some(&Value::Bool(true))) {
                known.push(current.clone());
            } else {
                eprintln!("kudari: Sway did not take the place of the window");
            }
        }
        id
    }
}

impl Compositor for Sway {
    /// The screen with the focus, on which new windows open.
    fn active_output(&self) -> Option<String> {
        name(focused(&self.ask(Ask::Outputs, "").ok()?)?)
    }

    /// The size of the area that bars leave free on a screen.
    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        free_area(&self.ask(Ask::Workspaces, "").ok()?, output)
    }

    /// Has the window open at the top of `output`, `left` from its left edge, and moves it there
    /// if it is open. Gives the id with which the window has to open for that: Sway places a
    /// window as it appears, by the rules that it has then.
    fn place(&self, output: &str, left: i32) -> Option<String> {
        let mut places = self.places();
        places.current = steps(output, left);
        // While Kudari is closed, Sway finds no window for this, and an open one may be on that
        // screen already.
        let _ = self.ask(
            Ask::Run,
            &format!("[app_id=\"^{}\"] {}", pattern(WINDOW), places.current),
        );
        Some(self.id(&mut places))
    }

    /// Once the window is open: puts it in its place if Sway has no rule for it any more, as after
    /// it read its configuration anew, and gives the id for the next time.
    fn opened(&self) -> Option<String> {
        if !tiled(&self.ask(Ask::Tree, "").ok()?) {
            return None;
        }
        let mut places = self.places();
        places.known.clear();
        let window = pattern(WINDOW);
        let _ = self.ask(
            Ask::Run,
            &format!(
                "[app_id=\"^{window}\"] floating enable, border none, {}, sticky enable",
                places.current
            ),
        );
        Some(self.id(&mut places))
    }

    /// Sway tells which file it read: without one of the user, that is the one in `/etc`.
    fn key_line(&self, program: &Starter) -> Option<KeyLine> {
        let version = self.ask(Ask::Version, "").ok();
        let read = version
            .as_ref()
            .and_then(|it| it.get("loaded_config_file_name")?.as_str());
        Some(KeyLine {
            line: format!("bindsym F12 exec {}", program.word()),
            file: read.map_or_else(|| config_file("sway/config"), |file| shown(Path::new(file))),
            in_binds: false,
        })
    }
}

/// Whether the main window is one of the tiles. Sway shows floating windows as such.
fn tiled(node: &Value) -> bool {
    let text = |name: &str| node.get(name).and_then(Value::as_str).unwrap_or_default();
    let inside = |name: &str| {
        node.get(name)
            .and_then(Value::as_array)
            .is_some_and(|nodes| nodes.iter().any(tiled))
    };
    text("app_id").starts_with(WINDOW) && text("type") == "con" || inside("nodes") || inside("floating_nodes")
}

fn message(what: Ask, text: &str) -> Vec<u8> {
    let length = u32::try_from(text.len()).unwrap_or_default();
    [
        MAGIC,
        &length.to_ne_bytes()[..],
        &(what as u32).to_ne_bytes(),
        text.as_bytes(),
    ]
    .concat()
}

/// How long the answer with this head is.
fn length(head: &[u8]) -> Option<usize> {
    let bytes = head.strip_prefix(MAGIC)?.first_chunk()?;
    usize::try_from(u32::from_ne_bytes(*bytes))
        .ok()
        .filter(|&length| length <= LONGEST)
}

fn pattern(id: &str) -> String {
    id.replace('.', "\\.")
}

/// Sway gives a window the focus as it opens, but not where the rule moves it to another screen.
fn rule(id: &str, place: &str) -> String {
    let id = pattern(id);
    format!("for_window [app_id=\"^{id}$\"] \"floating enable, border none, {place}, sticky enable, focus\"")
}

/// The commands that bring the window to its place.
fn steps(output: &str, left: i32) -> String {
    if output.is_empty() || output.contains(['"', '\\', ',', ';', ' ']) {
        // Sway has no such names, and opens the window on the screen with the focus then.
        format!("move position {left} 0")
    } else {
        format!("move container to output {output}, move position {left} 0")
    }
}

fn free_area(workspaces: &Value, output: &str) -> Option<(i32, i32)> {
    let shows = |workspace: &&Value| {
        workspace.get("visible").and_then(Value::as_bool) == Some(true)
            && workspace.get("output").and_then(Value::as_str) == Some(output)
    };
    let area = workspaces.as_array()?.iter().find(shows)?.get("rect")?;
    let side = |name: &str| area.get(name)?.as_i64().and_then(|side| i32::try_from(side).ok());
    Some((side("width")?, side("height")?))
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use serde_json::json;

    use super::super::tests::Folder;
    use super::*;

    /// A Sway that gives each of `answers` once, and what it was asked.
    fn sway(folder: &Folder, answers: Vec<Vec<u8>>) -> (Sway, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        let socket = folder.0.join("sway");
        let listener = UnixListener::bind(&socket).unwrap();
        let heard = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut head = [0; MAGIC.len() + HEAD];
                    stream.read_exact(&mut head).unwrap();
                    let mut text = vec![0; length(&head).unwrap()];
                    stream.read_exact(&mut text).unwrap();
                    stream.write_all(&answer).unwrap();
                    [head.to_vec(), text].concat()
                })
                .collect()
        });
        (Sway::at(socket), heard)
    }

    fn answer(value: &Value) -> Vec<u8> {
        message(Ask::Run, &value.to_string())
    }

    #[test]
    fn questions_and_answers_go_through_the_socket() {
        let folder = Folder::new("answers");
        let outputs = json!([{"name": "DP-1", "focused": false}, {"name": "DP-2", "focused": true}]);
        let workspaces = json!([
            {"output": "DP-1", "visible": true, "rect": {"x": 0, "y": 30, "width": 1920, "height": 1050}},
            {"output": "DP-2", "visible": false, "rect": {"x": 0, "y": 0, "width": 1, "height": 1}},
            {"output": "DP-2", "visible": true, "rect": {"x": 1920, "y": 0, "width": 2560, "height": 1440}},
        ]);
        let (sway, heard) = sway(&folder, [&outputs, &workspaces, &workspaces].map(answer).to_vec());
        assert_eq!(sway.active_output().as_deref(), Some("DP-2"));
        assert_eq!(sway.work_area("DP-2"), Some((2560, 1440)));
        assert_eq!(sway.work_area("DP-3"), None);
        let heard = heard.join().unwrap();
        assert_eq!(heard[0], b"i3-ipc\0\0\0\0\x03\0\0\0");
        assert_eq!(heard[1], b"i3-ipc\0\0\0\0\x01\0\0\0");
    }

    /// What Sway was told to do.
    fn orders(heard: std::thread::JoinHandle<Vec<Vec<u8>>>) -> Vec<String> {
        let text = |message: Vec<u8>| String::from_utf8(message[MAGIC.len() + HEAD..].to_vec()).unwrap();
        heard.join().unwrap().into_iter().map(text).collect()
    }

    #[test]
    fn each_place_has_one_rule_and_a_number() {
        let folder = Folder::new("places");
        let done = || answer(&json!([{"success": true}]));
        let none = || answer(&json!([{"success": false, "error": "No matching node."}]));
        let (sway, heard) = sway(
            &folder,
            vec![none(), done(), none(), done(), done(), none(), none(), none(), done()],
        );
        let id = |number: usize| format!("io.github.marcjose.kudari.window.{number}");
        assert_eq!(sway.place("DP-1", 96), Some(id(0)));
        assert_eq!(sway.place("DP-2", 96), Some(id(1)));
        assert_eq!(sway.place("DP-1", 96), Some(id(0)), "the rule is there already");
        assert_eq!(sway.place("DP-1", 0), Some(id(2)));
        assert_eq!(
            sway.place("DP-1", 0),
            Some(id(2)),
            "Sway refused the rule, so it gets it again"
        );
        let window = "[app_id=\"^io\\.github\\.marcjose\\.kudari\\.window\\.\"]";
        let orders = orders(heard);
        assert_eq!(
            orders[0],
            format!("{window} move container to output DP-1, move position 96 0")
        );
        assert_eq!(
            orders[1],
            "for_window [app_id=\"^io\\.github\\.marcjose\\.kudari\\.window\\.0$\"] \"floating enable, border none, \
             move container to output DP-1, move position 96 0, sticky enable, focus\"; \
             for_window [app_id=\"^io\\.github\\.marcjose\\.kudari$\"] floating enable"
        );
        assert!(!orders[3].contains(DIALOGS), "once is enough");
        assert!(orders[3].contains("window\\.1$") && orders[3].contains("DP-2"));
        assert!(orders[4].starts_with(window), "only the place, without a rule");
        assert!(orders[6].contains("window\\.2$") && orders[8] == orders[6]);
    }

    #[test]
    fn a_window_among_the_tiles_gets_its_rule_back() {
        let tree = |kind: &str, id: &str| {
            let window = json!({"type": kind, "app_id": id, "nodes": [], "floating_nodes": []});
            let (nodes, floating) = if kind == "con" {
                (json!([window]), json!([]))
            } else {
                (json!([]), json!([window]))
            };
            json!({"type": "root", "nodes": [{"type": "output", "nodes": [{"type": "workspace", "nodes": nodes, "floating_nodes": floating}]}]})
        };
        assert!(!tiled(&tree("floating_con", "io.github.marcjose.kudari.window.0")));
        assert!(!tiled(&tree("con", "io.github.marcjose.kudari")), "the settings");

        let folder = Folder::new("tiles");
        let done = || answer(&json!([{"success": true}]));
        let lost = answer(&tree("con", "io.github.marcjose.kudari.window.1"));
        let kept = answer(&tree("floating_con", "io.github.marcjose.kudari.window.0"));
        let (sway, heard) = sway(
            &folder,
            vec![done(), done(), done(), done(), lost, done(), done(), kept],
        );
        sway.place("DP-1", 96);
        sway.place("DP-2", 0);
        assert_eq!(sway.opened().as_deref(), Some("io.github.marcjose.kudari.window.0"));
        assert_eq!(sway.opened(), None);
        let orders = orders(heard);
        assert!(
            orders[5].contains("floating enable") && orders[5].contains("DP-2") && !orders[5].contains("for_window")
        );
        assert!(orders[6].ends_with(DIALOGS), "Sway forgot that, too");
        assert!(orders[6].starts_with("for_window") && orders[6].contains("window\\.0$") && orders[6].contains("DP-2"));
    }

    #[test]
    fn the_key_goes_into_the_file_that_sway_read() {
        let folder = Folder::new("sway-key");
        let version = |file: &str| message(Ask::Version, &json!({"loaded_config_file_name": file}).to_string());
        let home = kudari_core::process::home().unwrap().join(".config/sway/config");
        let (sway, heard) = sway(
            &folder,
            vec![
                version("/etc/sway/config"),
                version(home.to_str().unwrap()),
                message(Ask::Version, "{}"),
            ],
        );
        let key = || sway.key_line(&Starter("/opt/a b/kudari".into())).unwrap();
        let first = key();
        assert_eq!(first.line, "bindsym F12 exec '/opt/a b/kudari'");
        assert_eq!(first.file, "/etc/sway/config");
        assert!(!first.in_binds);
        assert_eq!(key().file, "~/.config/sway/config");
        assert!(key().file.ends_with("/sway/config"), "an older Sway");
        assert_eq!(heard.join().unwrap()[0], message(Ask::Version, ""));
    }

    #[test]
    fn a_wrong_answer_is_none() {
        let folder = Folder::new("wrong");
        let mut long = message(Ask::Outputs, "");
        long.splice(6..10, u32::MAX.to_ne_bytes());
        let answers = vec![
            b"HTTP/1.1 400 Bad".to_vec(),
            long,
            answer(&json!({"focused": 1})),
            Vec::new(),
        ];
        let count = answers.len();
        let (sway, heard) = sway(&folder, answers);
        for _ in 0..count {
            assert_eq!(sway.active_output(), None);
        }
        heard.join().unwrap();
    }

    #[test]
    fn the_name_of_a_screen_runs_no_command() {
        for odd in ["", "a, exec evil", "a\"; exec evil", "a;b", "a\\"] {
            assert_eq!(steps(odd, 5), "move position 5 0", "{odd}");
        }
    }
}
