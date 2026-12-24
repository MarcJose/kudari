# Releases

Versions follow [Semantic Versioning](https://semver.org). How a release is made is in
[RELEASING.md](../RELEASING.md). Each release on GitHub contains:

| File | What it is |
|---|---|
| `kudari-X.Y.Z.tar.xz` | the source, with all Rust crates, so it builds without network |
| `kudari-X.Y.Z-x86_64-linux.tar.xz` | the installed files under `usr/`, built on Arch Linux |
| `kudari-X.Y.Z-x86_64-ubuntu26.04.deb` | the package for Ubuntu 26.04 |
| `kudari-X.Y.Z-x86_64-fedora45.rpm` | the package for Fedora 45 |
| `kudari-X.Y.Z-x86_64-opensuse-tumbleweed.rpm` | the package for openSUSE Tumbleweed |
| `kudari-cosmic-X.Y.Z*` | the same files for `kudari-cosmic`, the interface for COSMIC: source, packages and SBOMs |
| `kudari-gnome-X.Y.Z*` | the same files for `kudari-gnome`, the interface for GNOME |
| `kudari-X.Y.Z.cdx.json`, `kudari-X.Y.Z.spdx.json` | SBOMs of the source in CycloneDX and SPDX |
| `kudari-X.Y.Z-x86_64-windows.msix` | the package for Windows 11 |
| `kudari-X.Y.Z-x86_64-windows.zip` | the same program to unpack and run, without installing |
| `kudari-X.Y.Z-x86_64-windows.cer` | the certificate that signs both |
| `kudari-X.Y.Z-x86_64-windows.cdx.json` | the SBOM of the Windows packages: the crates, Qt, the runtime of Visual C++ and the console host of Windows Terminal |
| `kudari-X.Y.Z-aarch64-macos.dmg` | the disk image with `Kudari.app` for macOS 15 or newer on Apple silicon |
| `kudari-X.Y.Z-aarch64-macos.zip` | the same `Kudari.app` in an archive |
| `kudari-X.Y.Z-aarch64-macos.cdx.json` | the SBOM of `Kudari.app` |
| `MarcJose.Kudari*.yaml` | the manifests for winget |
| `SHA256SUMS`, `SHA512SUMS` | checksums of all files, and of the `kudari-*` files |
| `*.sigstore.json` | the Sigstore signatures of the checksums |
| `kudari-X.Y.Z.intoto.jsonl` | the build provenance of the `kudari-*` files |

## Checking a download

Sigstore signs the checksums without a key. The signature names the workflow and the tag
that made them. With [cosign](https://docs.sigstore.dev/cosign/), check the
signature, then the files:

```sh
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
    --certificate-oidc-issuer https://token.actions.githubusercontent.com \
    --certificate-identity-regexp '^https://github.com/MarcJose/kudari/\.github/workflows/release\.yml@refs/tags/v'
sha256sum --check --ignore-missing SHA256SUMS
```

Every `kudari-*` file also has a build provenance attestation, which the GitHub CLI checks:

```sh
gh attestation verify kudari-0.11.0.tar.xz --repo MarcJose/kudari
```

The release carries the same attestation, which checks the file without asking GitHub for
it:

```sh
gh attestation verify kudari-0.11.0.tar.xz --repo MarcJose/kudari \
    --bundle kudari-0.11.0.intoto.jsonl
```

## The packages for Linux

The release workflow builds the `.deb` and `.rpm` packages in a container of their
distribution, checks them, installs them and starts Kudari from them. They are not checked for
reproducibility, and no distribution signs them; the checksums and their signatures cover
them like the other files. Debian 13 is missing: its KDE Frameworks 6.13 and Plasma 6.3 are
older than Kudari needs.

Kudari has three interfaces on Linux, each with a source tarball and packages: `kudari`, with Qt, for
KDE Plasma, Sway, Hyprland and niri, `kudari-cosmic` for COSMIC, and `kudari-gnome` for GNOME 50 and 51.
They can be installed together.

On Arch Linux, the AUR has two packages of each interface, which exclude each other:

| Package | Latest release | Newest state of `main` |
|---|---|---|
| `kudari` | [`kudari-bin`](https://aur.archlinux.org/packages/kudari-bin) | [`kudari-git`](https://aur.archlinux.org/packages/kudari-git) |
| `kudari-gnome` | [`kudari-gnome-bin`](https://aur.archlinux.org/packages/kudari-gnome-bin) | [`kudari-gnome-git`](https://aur.archlinux.org/packages/kudari-gnome-git) |
| `kudari-cosmic` | [`kudari-cosmic-bin`](https://aur.archlinux.org/packages/kudari-cosmic-bin) | [`kudari-cosmic-git`](https://aur.archlinux.org/packages/kudari-cosmic-git) |

The `-bin` packages install the package of a release, as the release workflow built it. The
`-git` packages build the newest state of `main` from source.

## The packages for Windows

A self-signed certificate of Kudari, valid for three years, signs the program in both and
the MSIX package. Every release has the same one until its renewal. Windows installs an
MSIX package only from a publisher it trusts, so you have to trust the certificate first,
as the README shows. Check the `.cer` file like any other download, through
`SHA256SUMS` and its signature as shown earlier, and on Windows that it signed the package:

```powershell
Get-AuthenticodeSignature kudari-0.11.0-x86_64-windows.msix | Format-List Status, SignerCertificate
```

The packages bring Qt, the runtime of Visual C++ and the console host of Windows Terminal
(`conpty.dll` and `OpenConsole.exe`) along, with their licenses under
`licenses\`. They are not reproducible: the compiler of Microsoft writes the time of the
build into the program.

## The packages for macOS

The disk image and the archive hold the same `Kudari.app`, for macOS 15 or newer on Apple silicon. It
has a signature without a certificate, which shows that nothing changed the program but not who made
it. So macOS asks before the first start, as the README shows, and `SHA256SUMS` and its signature tell
where the download comes from. The release workflow checks the packages and uses the program with
`tests/macos/gui.py` before it publishes them. They are not checked for reproducibility.

## Rebuilding the package

The packages whose names end in `-x86_64-linux.tar.xz`, one for each interface, are reproducible. On
Arch Linux, each can be rebuilt from its source tarball:

```sh
tools/dist.sh binary kudari-0.11.0.tar.xz out/
```

With the same versions of Rust, Qt and the other Arch packages as the release build, the result
matches the published one byte for byte, wherever it builds. The release workflow checks
that with two builds on separate runners before it publishes.

The packages for COSMIC and GNOME build in a folder of their own in `/tmp`, as the place of the sources
decides about the order of their code.
