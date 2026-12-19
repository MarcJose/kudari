// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Hyprland answers at a socket, with one connection for each question.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Compositor, LONGEST, connect, focused, name};

pub struct Hyprland(pub PathBuf);

/// Where Hyprland says that it listens.
pub fn socket(directory: &Path) -> Option<PathBuf> {
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(directory.join("hypr").join(instance).join(".socket.sock"))
}

impl Hyprland {
    fn screens(&self) -> io::Result<Value> {
        let mut stream = connect(&self.0)?;
        stream.write_all(b"j/monitors")?;
        let mut answer = Vec::new();
        stream.take(LONGEST as u64).read_to_end(&mut answer)?;
        serde_json::from_slice(&answer).map_err(Into::into)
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
    fn a_screen_without_a_size_has_no_free_area() {
        assert_eq!(free_area(&json!({"width": 1920, "height": 1080, "scale": 0.0})), None);
        assert_eq!(free_area(&json!({"scale": 1.0})), None);
        assert_eq!(
            free_area(&json!({"width": 1920, "height": 1080, "scale": 2.0})),
            Some((960, 540))
        );
    }
}
