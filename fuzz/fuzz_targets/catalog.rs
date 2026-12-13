// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The Windows front end reads the translations of `po/` itself. A broken or foreign
//! catalogue must be read without harm, and so must the markup of its texts.

#![no_main]

use kudari_core::gettext::{Catalog, escape, markup};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let catalog = Catalog::parse(text);
    let _ = catalog.get("", text);
    let _ = markup(text);
    let _ = escape(text);
});
