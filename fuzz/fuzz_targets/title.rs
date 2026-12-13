// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The title of a tab fills in a format the user writes, with the title a program sets and,
//! while `ssh` runs, the user, host and command from its command line.

#![no_main]

use std::path::PathBuf;

use kudari_core::process::{Programs, Signal};
use kudari_core::title::title;
use libfuzzer_sys::fuzz_target;

/// `ssh` in the foreground, with the given command line.
struct Ssh(Vec<String>);

impl Programs for Ssh {
    fn is_busy(&self) -> bool {
        true
    }

    fn working_directory(&self) -> Option<PathBuf> {
        Some(PathBuf::from("/srv/src"))
    }

    fn name(&self) -> Option<String> {
        Some("ssh".into())
    }

    fn arguments(&self) -> Option<Vec<String>> {
        Some(self.0.clone())
    }

    fn signal(&self, _signal: Signal) {}

    fn supports(&self, _signal: Signal) -> bool {
        false
    }

    fn set_flow_control(&self, _enabled: bool) {}
}

fuzz_target!(|text: &str| {
    // Lines: the formats, the title of the program, then the command line of ssh.
    let mut lines = text.split('\n');
    let format = lines.next().unwrap_or_default();
    let remote_format = lines.next().unwrap_or_default();
    let window_title = lines.next().unwrap_or_default();
    let mut arguments = vec!["ssh".to_string()];
    arguments.extend(lines.flat_map(|line| line.split(' ')).map(str::to_string));
    let directory = || Some(PathBuf::from("/home/ada/src"));
    let _ = title(&Ssh(arguments), &directory, format, remote_format, window_title);
});
