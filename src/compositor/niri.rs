// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! niri answers at a socket, with a line for each question. It does not tell what its panels
//! leave free, so the window takes its share of the whole screen.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;

use serde_json::Value;

use super::{Compositor, LONGEST, Starter, config_file, connect, name, string};
use crate::services::KeyLine;

pub struct Niri(pub PathBuf);

/// Where niri says that it listens.
pub fn socket() -> Option<PathBuf> {
    std::env::var_os("NIRI_SOCKET").map(PathBuf::from)
}

impl Compositor for Niri {
    fn active_output(&self) -> Option<String> {
        let mut stream = connect(&self.0).ok()?;
        stream.write_all(b"\"FocusedOutput\"\n").ok()?;
        let mut answer = String::new();
        BufReader::new(stream.take(LONGEST as u64))
            .read_line(&mut answer)
            .ok()?;
        let answer: Value = serde_json::from_str(&answer).ok()?;
        name(answer.pointer("/Ok/FocusedOutput")?)
    }

    /// niri runs a program without a shell.
    fn key_line(&self, program: &Starter) -> Option<KeyLine> {
        Some(KeyLine {
            line: format!("F12 {{ spawn {}; }}", string(&program.0)),
            file: config_file("niri/config.kdl"),
            in_binds: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Folder, desktop};
    use super::*;

    #[test]
    fn niri_tells_the_screen_in_use() {
        let folder = Folder::new("niri");
        let answers = [
            "{\"Ok\":{\"FocusedOutput\":{\"name\":\"DP-2\",\"make\":\"Some\",\"logical\":{\"x\":0,\"y\":0}}}}\n",
            "{\"Ok\":{\"FocusedOutput\":null}}\n",
            "{\"Err\":\"error parsing request\"}\n",
            "",
        ];
        let (socket, heard) = desktop(&folder, &answers);
        let niri = Niri(socket);
        assert_eq!(niri.active_output().as_deref(), Some("DP-2"));
        assert_eq!(niri.active_output(), None, "no screen has the focus");
        assert_eq!(niri.active_output(), None);
        assert_eq!(niri.active_output(), None);
        assert_eq!(heard.join().unwrap(), ["\"FocusedOutput\"\n"; 4]);
        assert_eq!(niri.work_area("DP-2"), None);
    }

    #[test]
    fn niri_gets_a_key_in_its_binds() {
        let key = Niri(PathBuf::new())
            .key_line(&Starter("/opt/my \"own\"/kudari".into()))
            .unwrap();
        assert_eq!(key.line, r#"F12 { spawn "/opt/my \"own\"/kudari"; }"#);
        assert!(key.file.ends_with("/niri/config.kdl") && key.in_binds);
    }
}
