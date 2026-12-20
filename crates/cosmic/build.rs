// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

use std::fmt::Write;
use std::path::Path;

/// Puts the catalogues of `po/` into the program, as a list of language and text.
fn main() -> std::io::Result<()> {
    // As Kudari with Qt: the addresses that the loader fills in take an eighth of the space.
    println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
    let po = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../po");
    println!("cargo:rerun-if-changed={}", po.display());
    let mut languages: Vec<_> = std::fs::read_dir(&po)?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("kudari.po").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    languages.sort();
    let mut code = String::from("/// The catalogues of `po/`.\npub const CATALOGUES: &[(&str, &str)] = &[\n");
    for language in languages {
        let path = po.join(&language).join("kudari.po").display().to_string();
        let _ = writeln!(code, "    ({language:?}, include_str!({path:?})),");
    }
    code.push_str("];\n");
    let folder = std::env::var_os("OUT_DIR").unwrap_or_default();
    std::fs::write(Path::new(&folder).join("catalogues.rs"), code)
}
