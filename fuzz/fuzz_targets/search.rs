// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search turns what the user types into a pattern for the search of the terminal, as
//! plain text or as a regular expression, with or without case.

#![no_main]

use kudari_core::view::search_pattern;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    let _ = search_pattern(text, flags & 1 != 0, flags & 2 != 0);
});
