// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What Kudari keeps of a panic: one line with its version, the thread, the place in the code
//! and the message, on stderr and, where no one reads stderr as under Windows, in a small file.
//!
//! Nothing else goes there: no contents of terminals, no environment and no arguments, which
//! can hold secrets. The message itself is what the code wrote for the panic.

use std::fs;
use std::io;
use std::panic::{Location, PanicHookInfo};
use std::path::{Path, PathBuf};

/// The most bytes the file keeps; older lines go first.
pub const MAX_LOG: usize = 64 * 1024;

/// Sets the hook for panics, once at the start of the program. `log` is the file that also
/// keeps the lines. With `RUST_BACKTRACE` set, the standard hook adds its trace of the stack.
pub fn install(log: Option<PathBuf>) {
    let standard = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let line = line_of(info);
        eprintln!("{line}");
        if let Some(log) = &log {
            // A panic must not end in a second one: a file that cannot be written is left.
            let _ = append(log, &line, MAX_LOG);
        }
        if std::env::var_os("RUST_BACKTRACE").is_some() {
            standard(info);
        }
    }));
}

fn line_of(info: &PanicHookInfo) -> String {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic without a message");
    let thread = std::thread::current();
    line(
        env!("CARGO_PKG_VERSION"),
        thread.name().unwrap_or("unnamed"),
        info.location(),
        message,
    )
}

/// The line for a panic, alone on its line so that it reads as one entry in a journal.
fn line(version: &str, thread: &str, location: Option<&Location>, message: &str) -> String {
    let place = location.map_or_else(
        || "an unknown place".to_string(),
        |location| format!("{}:{}:{}", location.file(), location.line(), location.column()),
    );
    let message = message.replace(['\r', '\n'], " ");
    format!("Kudari {version}: panic in thread '{thread}' at {place}: {message}")
}

/// Adds `line` to the file at `path`, which keeps at most `limit` bytes: the oldest whole
/// lines go first, but the newest always stays. The folder is made if it is missing.
fn append(path: &Path, line: &str, limit: usize) -> io::Result<()> {
    let mut text = fs::read(path).unwrap_or_default();
    let newest = text.len();
    text.extend_from_slice(line.as_bytes());
    text.push(b'\n');
    if text.len() > limit {
        let cut = text.len() - limit;
        let start = text
            .iter()
            .skip(cut)
            .position(|&byte| byte == b'\n')
            .map_or(newest, |end| cut + end + 1)
            .min(newest);
        text.drain(..start);
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_reads_as_one_line_with_version_place_and_message() {
        let here = Location::caller();
        let text = line("0.7.0", "pty 3", Some(here), "index 9\nout of range");
        assert_eq!(
            text,
            format!(
                "Kudari 0.7.0: panic in thread 'pty 3' at {}:{}:{}: index 9 out of range",
                here.file(),
                here.line(),
                here.column()
            )
        );
        assert_eq!(
            line("0.7.0", "main", None, "x"),
            "Kudari 0.7.0: panic in thread 'main' at an unknown place: x"
        );
    }

    #[test]
    fn the_file_keeps_the_newest_whole_lines() {
        let folder = std::env::temp_dir().join(format!("kudari-panics-{}", std::process::id()));
        let path = folder.join("deeper").join("panics.log");
        let _ = fs::remove_dir_all(&folder);
        append(&path, "first", 20).unwrap();
        append(&path, "second", 20).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\nsecond\n");
        // Past the limit the oldest line goes whole, never half of it.
        append(&path, "third one", 20).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second\nthird one\n");
        // A line longer than the limit stays whole, alone.
        append(&path, "a line far longer than twenty bytes", 20).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "a line far longer than twenty bytes\n"
        );
        append(&path, "next", 20).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
        let _ = fs::remove_dir_all(&folder);
    }
}
