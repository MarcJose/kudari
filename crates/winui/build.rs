// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn output(name: &str) -> PathBuf {
    Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join(name)
}

/// Puts the catalogues of `po/` into the program, as a list of language and text.
fn embed_catalogues() -> std::io::Result<()> {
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
    std::fs::write(output("catalogues.rs"), code)
}

/// Compiles the shaders, which takes the compiler of Windows. Elsewhere, where the program is
/// only checked, they are empty.
#[cfg(windows)]
fn compile_shaders() -> std::io::Result<()> {
    use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
    use windows::core::PCSTR;

    let code = std::fs::read("shaders/glyph.hlsl")?;
    for (entry, target) in [("corner", "vs_5_0"), ("pixel", "ps_5_0")] {
        let zero = |text: &str| [text.as_bytes(), &[0]].concat();
        let (name, target) = (zero(entry), zero(target));
        let (mut shader, mut errors) = (None, None);
        // SAFETY: the code comes with its length, and the texts end with a zero.
        let result = unsafe {
            D3DCompile(
                code.as_ptr().cast(),
                code.len(),
                None,
                None,
                None,
                PCSTR(name.as_ptr()),
                PCSTR(target.as_ptr()),
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &raw mut shader,
                Some(&raw mut errors),
            )
        };
        let bytes = |blob: &windows::Win32::Graphics::Direct3D::ID3DBlob| {
            // SAFETY: the blob owns as many bytes as it says.
            unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }.to_vec()
        };
        let told = errors
            .as_ref()
            .map(|errors| String::from_utf8_lossy(&bytes(errors)).into_owned());
        let Some(shader) = shader else {
            let told = told.unwrap_or_else(|| format!("{result:?}"));
            return Err(std::io::Error::other(told));
        };
        std::fs::write(output(&format!("{entry}.cso")), bytes(&shader))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn compile_shaders() -> std::io::Result<()> {
    std::fs::write(output("corner.cso"), [])?;
    std::fs::write(output("pixel.cso"), [])
}

/// Puts the icon beside the program, where the tray and the notifications take it from.
#[cfg(windows)]
fn copy_icon() -> std::io::Result<()> {
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../windows/icons/kudari.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let out = output("");
    let folder = out
        .ancestors()
        .find(|folder| folder.ends_with("build"))
        .and_then(Path::parent);
    let folder = folder.ok_or_else(|| std::io::Error::other("no folder for the program"))?;
    std::fs::copy(icon, folder.join("kudari.ico")).map(|_| ())
}

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=shaders/glyph.hlsl");
    embed_catalogues()?;
    compile_shaders()?;
    // Puts the parts of WinUI beside the program, so that nothing has to be installed.
    #[cfg(windows)]
    {
        copy_icon()?;
        windows_reactor_setup::as_self_contained();
    }
    Ok(())
}
