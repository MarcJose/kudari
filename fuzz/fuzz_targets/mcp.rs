// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! `kudari mcp` answers the JSON-RPC messages of an agent, one per line. Any input must
//! get answers without harm, each of them one line of JSON.

#![no_main]

use kudari_core::mcp::{Instance, serve};
use libfuzzer_sys::fuzz_target;

/// A Kudari with one terminal that does what it is asked.
struct Kudari;

impl Instance for Kudari {
    fn terminals(&self) -> Result<String, String> {
        Ok(r#"[{"session": 1, "terminals": [{"id": 1, "title": "Shell"}]}]"#.into())
    }

    fn read_terminal(&self, _terminal: i32, lines: u32) -> Result<String, String> {
        Ok("$ ls\n".repeat(lines.min(100) as usize))
    }

    fn send_text(&self, _terminal: i32, text: &str, _execute: bool) -> Result<String, String> {
        Ok(text.into())
    }

    fn send_key(&self, _terminal: i32, _key: &str) -> Result<(), String> {
        Ok(())
    }

    fn open_session(&self, title: &str) -> Result<String, String> {
        Ok(title.into())
    }

    fn close_session(&self, _session: i32) -> Result<(), String> {
        Err("No such session.".into())
    }
}

fuzz_target!(|data: &[u8]| {
    let mut output = Vec::new();
    let _ = serve(&Kudari, data, &mut output);
    for line in output.split(|&byte| byte == b'\n').filter(|line| !line.is_empty()) {
        assert!(
            serde_json::from_slice::<serde_json::Value>(line).is_ok(),
            "an answer is no JSON"
        );
    }
});
