// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Hyprland answers at a socket, with one connection for each question.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Compositor, LONGEST, Starter, config_file, connect, focused, name, string};
use crate::services::KeyLine;

pub struct Hyprland(pub PathBuf);

/// Where Hyprland says that it listens.
pub fn socket(directory: &Path) -> Option<PathBuf> {
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(directory.join("hypr").join(instance).join(".socket.sock"))
}

impl Hyprland {
    fn ask(&self, question: &str) -> io::Result<Value> {
        let mut stream = connect(&self.0)?;
        stream.write_all(question.as_bytes())?;
        let mut answer = Vec::new();
        stream.take(LONGEST as u64).read_to_end(&mut answer)?;
        serde_json::from_slice(&answer).map_err(Into::into)
    }

    fn screens(&self) -> io::Result<Value> {
        self.ask("j/monitors")
    }
}

impl Compositor for Hyprland {
    fn active_output(&self) -> Option<String> {
        name(focused(&self.screens().ok()?)?)
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        let screens = self.screens().ok()?;
        free_area(
            screens
                .as_array()?
                .iter()
                .find(|screen| name(screen).as_deref() == Some(output))?,
        )
    }

    /// Newer versions of Hyprland tell whether they read Lua; older ones had a language of their
    /// own. The portal for shortcuts is of no use: Hyprland does not give a program the key that it
    /// asks for, and the user has to write a line for that as well.
    fn key_line(&self, program: &Starter) -> Option<KeyLine> {
        let status = self.ask("j/status").ok();
        let reads = status.as_ref().and_then(|it| it.get("configProvider")?.as_str());
        let (line, file) = if reads == Some("lua") {
            let command = string(&program.word());
            (
                format!("hl.bind(\"F12\", hl.dsp.exec_cmd({command}))"),
                "hypr/hyprland.lua",
            )
        } else {
            (format!("bind = , F12, exec, {}", program.word()), "hypr/hyprland.conf")
        };
        Some(KeyLine {
            line,
            file: config_file(file),
            in_binds: false,
        })
    }
}

/// Hyprland tells the pixels of the mode, before it turns and scales the screen, and what the
/// panels take at the left, the top, the right and the bottom, after that.
fn free_area(screen: &Value) -> Option<(i32, i32)> {
    let pixels = |side: &str| screen.get(side)?.as_f64();
    let (mut width, mut height) = (pixels("width")?, pixels("height")?);
    if screen.get("transform").and_then(Value::as_u64).unwrap_or_default() % 2 == 1 {
        (width, height) = (height, width);
    }
    let scale = pixels("scale").filter(|&scale| scale > 0.0)?;
    let reserved = screen.get("reserved").and_then(Value::as_array);
    let taken = |side: usize| reserved?.get(side)?.as_f64();
    let left = |length: f64, sides: [usize; 2]| {
        let panels: f64 = sides.into_iter().filter_map(taken).sum();
        (length / scale).round() - panels
    };
    Some((left(width, [0, 2]) as i32, left(height, [1, 3]) as i32))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::{Folder, desktop};
    use super::*;

    #[test]
    fn hyprland_tells_the_screen_in_use_and_its_free_area() {
        let folder = Folder::new("hyprland");
        let screens = json!([
            {"name": "DP-1", "width": 1920, "height": 1080, "scale": 1.0, "transform": 0, "reserved": [0, 30, 0, 0], "focused": false},
            {"name": "DP-2", "width": 3840, "height": 2160, "scale": 1.5, "transform": 1, "reserved": [10, 0, 20, 40], "focused": true},
        ])
        .to_string();
        let (socket, heard) = desktop(
            &folder,
            &[&screens, &screens, &screens, &screens, "unknown request", "[]"],
        );
        let hyprland = Hyprland(socket);
        assert_eq!(hyprland.active_output().as_deref(), Some("DP-2"));
        assert_eq!(hyprland.work_area("DP-1"), Some((1920, 1050)));
        assert_eq!(hyprland.work_area("DP-2"), Some((1410, 2520)), "turned and scaled");
        assert_eq!(hyprland.work_area("DP-3"), None);
        assert_eq!(hyprland.active_output(), None);
        assert_eq!(hyprland.active_output(), None);
        assert!(heard.join().unwrap().iter().all(|question| question == "j/monitors"));
        assert_eq!(hyprland.active_output(), None, "nobody listens");
    }

    #[test]
    fn hyprland_gets_a_key_in_the_language_it_reads() {
        let folder = Folder::new("hyprland-key");
        let answers = [
            r#"{"configProvider": "lua", "backend": "drm"}"#,
            r#"{"configProvider": "hyprlang"}"#,
            "unknown request",
        ];
        let (socket, heard) = desktop(&folder, &answers);
        let hyprland = Hyprland(socket);
        let key = || hyprland.key_line(&Starter("/opt/a b/kudari".into())).unwrap();
        let lua = key();
        assert_eq!(lua.line, r#"hl.bind("F12", hl.dsp.exec_cmd("'/opt/a b/kudari'"))"#);
        assert!(lua.file.ends_with("/hypr/hyprland.lua") && !lua.in_binds);
        for older in [key(), key()] {
            assert_eq!(older.line, "bind = , F12, exec, '/opt/a b/kudari'");
            assert!(older.file.ends_with("/hypr/hyprland.conf"));
        }
        assert_eq!(heard.join().unwrap(), ["j/status"; 3]);
    }

    #[test]
    fn a_screen_without_a_size_has_no_free_area() {
        assert_eq!(free_area(&json!({"width": 1920, "height": 1080, "scale": 0.0})), None);
        assert_eq!(free_area(&json!({"scale": 1.0})), None);
        assert_eq!(
            free_area(&json!({"width": 1920, "height": 1080, "scale": 2.0})),
            Some((960, 540))
        );
    }
}
