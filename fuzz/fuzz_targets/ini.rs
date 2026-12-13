// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings, the profiles of Konsole and the schemes of colours are files in the INI
//! dialect of KConfig, which other programs and the user write as well.

#![no_main]

use kudari_core::ini::parse_ini;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = parse_ini(text);
});
