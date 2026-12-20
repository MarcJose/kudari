// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The exit code of `kudari.exe` comes through `kudari.com` as it is, also that of a crash,
//! which is larger than 255 on Windows. A copy of this very program stands in for
//! `kudari.exe`, so it has a `main` of its own instead of the test harness.

use std::path::Path;
use std::process::{Command, exit};
use std::{env, fs, io};

/// That of an access violation; elsewhere a code has only 8 bits.
const CODE: i32 = if cfg!(windows) {
    0xC000_0005_u32.cast_signed()
} else {
    42
};

fn main() -> io::Result<()> {
    if env::args().nth(1).as_deref() == Some("--version") {
        exit(CODE);
    }
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("exit-code");
    fs::create_dir_all(&directory)?;
    fs::copy(env::current_exe()?, directory.join("kudari.exe"))?;
    let console = directory.join("kudari.com");
    fs::copy(env!("CARGO_BIN_EXE_kudari-console"), &console)?;
    let status = Command::new(&console).arg("--version").status()?;
    assert_eq!(status.code(), Some(CODE), "the exit code of kudari.exe");
    Ok(())
}
