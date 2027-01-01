# Kudari

[![CI](https://github.com/MarcJose/kudari/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/MarcJose/kudari/actions/workflows/ci.yml?query=branch%3Amain)
[![Security](https://github.com/MarcJose/kudari/actions/workflows/security.yml/badge.svg?branch=main)](https://github.com/MarcJose/kudari/actions/workflows/security.yml?query=branch%3Amain)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/MarcJose/kudari/badge)](https://scorecard.dev/viewer/?uri=github.com/MarcJose/kudari)
[![Release](https://img.shields.io/github/v/release/MarcJose/kudari)](https://github.com/MarcJose/kudari/releases/latest)
[![License: MIT](https://img.shields.io/github/license/MarcJose/kudari)](LICENSE)

A drop-down terminal for KDE Plasma on Wayland, for GNOME, for COSMIC, for Windows and for macOS. A
key, F12 by default on KDE, GNOME and macOS and Ctrl+F12 on Windows, slides a terminal down from the top of the screen,
over whatever window is open. The same key sends it away again, and the shells in it keep running.
Kudari keeps the workflow of [Yakuake](https://apps.kde.org/yakuake), built anew in Rust and QML,
with Kirigami on KDE, the controls of GNOME, COSMIC and macOS there, and the look of Windows 11 on
Windows.
It also runs on Sway, Hyprland and niri.

The name is the Japanese 下り, *kudari*, "downwards", as the terminal comes down from the top
of the screen.

![Kudari on KDE Plasma: three tabs, the first with two terminals side by side](docs/screenshots/kde-terminal.png)

## What it does

- **Always one key away.** The window appears on a global shortcut, on the screen of your
  choice, with the width, height and position you set. A grip below it changes the height.
- **Sessions and splits.** Tabs in a single bar hold the sessions, and you can divide each
  session into several terminals, side by side or stacked.
- **Looks like your desktop.** Colors, fonts and icons come from the theme of Plasma, GNOME or
  COSMIC and follow it when it changes, so there are no color schemes to maintain.
- **A full terminal.** Search, a selection mode, markers in the scrollback, links to URLs
  and to files (which open in your editor at the right line), a badge, Konsole's
  `.keytab` key bindings.
- **Keeps an eye on things.** Notifications when a terminal shows activity, falls silent
  or its program ends, and locks against closing a session or typing into it by mistake.
- **Works with AI agents.** Through `kudari mcp`, an agent such as Claude Code reads the
  terminals and, if you allow it, types commands that you confirm with Return. Kudari asks
  you before each new agent gets access.
- **At home for Yakuake users.** The first start offers to take over the settings of
  Yakuake and the profile of Konsole, and the D-Bus interface has the methods of Yakuake,
  so scripts carry over.
- In the 24 official languages of the European Union, with a man page in English. Most
  translations were made by machine, and [corrections are welcome](CONTRIBUTING.md#translations).

## Screenshots

On each desktop, Kudari takes the look of its theme and its controls. The terminal is on the left, its
settings on the right.

<table>
  <tr><th colspan="2">KDE Plasma</th></tr>
  <tr>
    <td width="64%"><img src="docs/screenshots/kde-terminal.png" alt="Kudari on KDE Plasma: three tabs, the first with two terminals side by side"></td>
    <td width="36%"><img src="docs/screenshots/kde-settings.png" alt="The settings on KDE Plasma, in Kirigami"></td>
  </tr>
  <tr><th colspan="2">GNOME</th></tr>
  <tr>
    <td><img src="docs/screenshots/gnome-terminal.png" alt="Kudari on GNOME: three tabs, the first with two terminals side by side"></td>
    <td><img src="docs/screenshots/gnome-settings.png" alt="The settings on GNOME, with the controls of that desktop"></td>
  </tr>
  <tr><th colspan="2">COSMIC</th></tr>
  <tr>
    <td><img src="docs/screenshots/cosmic-terminal.png" alt="Kudari on COSMIC: three tabs, the first with two terminals side by side"></td>
    <td><img src="docs/screenshots/cosmic-settings.png" alt="The settings on COSMIC, with the controls of that desktop"></td>
  </tr>
  <tr><th colspan="2">Sway, Hyprland and niri, here niri</th></tr>
  <tr>
    <td><img src="docs/screenshots/niri-terminal.png" alt="Kudari on niri: three tabs, the first with two terminals side by side"></td>
    <td><img src="docs/screenshots/niri-settings.png" alt="The settings on niri, in the dark and with the accent color that the desktop tells"></td>
  </tr>
  <tr><th colspan="2">macOS</th></tr>
  <tr>
    <td><img src="docs/screenshots/macos-terminal.png" alt="Kudari on macOS: three tabs, the first with two terminals side by side"></td>
    <td><img src="docs/screenshots/macos-settings.png" alt="The settings on macOS, laid out as its own settings"></td>
  </tr>
  <tr><th colspan="2">Windows 11</th></tr>
  <tr>
    <td><img src="docs/screenshots/windows-terminal.png" alt="Kudari on Windows 11: PowerShell and the Command Prompt side by side"></td>
    <td><img src="docs/screenshots/windows-settings.png" alt="The settings on Windows 11, in the style of its own settings"></td>
  </tr>
</table>

## Why

Yakuake has been the drop-down terminal of KDE for many years. Kudari started as a rebuild
of it and aims to be a modern and safe successor that feels the same:

- **Made for Plasma on Wayland.** The window is a layer-shell surface, which the compositor
  places at the top of the screen, or, if other windows may cover it, a normal window that
  KWin places there. The interface uses QML and Kirigami, the way KDE builds applications
  today.
- **Memory-safe where it matters.** Rust handles what comes from outside: the output
  of programs with its control sequences, pasted text, D-Bus calls, and the files of Yakuake
  and Konsole that the import reads.
- **Safe by default.** Running commands from scripts is off until you switch it on, and so are
  AI agents. Even then, each new agent needs your OK, and its commands wait for your Return.
  Pasted text cannot inject control sequences, programs may write to the clipboard but not
  read it, links open only for `http`, `https` and `mailto` unless you allow more, and file
  links never start programs. [docs/usage.md](docs/usage.md#security) has the details.
- **Releases you can check.** The release workflow builds each release twice to show that
  it is reproducible, and publishes it with signatures, checksums, SBOMs and build
  provenance.

## How it works

```
┌──────────────────────────── Kudari ────────────────────────────┐
│  qml/         window, tab bar, settings    QML and Kirigami     │
│  crates/qt/   terminal item, controller    Rust, cxx-qt         │
│  crates/core/ terminals, sessions, input,  Rust,                │
│               settings, AI agents          alacritty_terminal   │
│  src/         settings file, D-Bus and     Rust                 │
│               themes on Plasma                                  │
│  crates/      scripts, AI agents, import   Rust, zbus           │
│   freedesktop/  from Yakuake, on Linux                          │
│  cpp/         shortcut, notifications,     C++ on KDE           │
│               links, tray, translations    Frameworks           │
│  crates/      window, settings file,       Rust, QML, Win32     │
│   windows/    agents on Windows                                 │
│  crates/      kudari.com, for the console  Rust                 │
│   console/    of Windows                                        │
│  crates/      the whole interface for      Rust, libcosmic      │
│   cosmic/     COSMIC, without Qt                                │
│  crates/      the same for GNOME, and an   Rust, GTK,           │
│   gnome/      extension for GNOME Shell    libadwaita           │
│  crates/      the same for macOS           Rust, AppKit         │
│   macos/                                                        │
└─────────────────────────────────────────────────────────────────┘
```

The terminal emulation is `alacritty_terminal`, the core of the Alacritty terminal. Kudari
runs each shell on its own pseudo-terminal, feeds its output to the emulator, and draws the
result in a QML item of its own, written in Rust. What does not depend on Qt or KDE, from
the input to the sessions, is in `crates/core`, and the Qt parts that another front end can
share are in `crates/qt`. cxx-qt connects the Rust code to Qt and QML. KDE Frameworks have no Rust bindings, so the ones Kudari uses, such as KGlobalAccel for
the global shortcut, KNotification and KIO, sit behind a thin C++ layer in `cpp/`. Layer
Shell Qt places the window. The settings live in `~/.config/kudarirc` on Plasma, in
`~/.config/kudari-gnome/kudari.ini` on GNOME, in `~/.config/kudari-cosmic/kudari.ini` on COSMIC,
in `%APPDATA%\Kudari\kudari.ini` on Windows, and in `~/Library/Application Support/Kudari/kudari.ini`
on macOS.

## Install

Linux has three packages, as Kudari has three interfaces there. Pick the one for your desktop:

| Package | Desktops |
|---|---|
| `kudari` | KDE Plasma, Sway, Hyprland, niri |
| `kudari-gnome` | GNOME 50 and 51 |
| `kudari-cosmic` | COSMIC |

With several installed, each desktop starts the right one, also by the command `kudari`.

### From the AUR

On Arch Linux, the [AUR](https://wiki.archlinux.org/title/Arch_User_Repository) has two
packages of each interface, of which you can install one at a time, next to those of the others:

| Package | Latest release | Newest state of `main` |
|---|---|---|
| `kudari` | [`kudari-bin`](https://aur.archlinux.org/packages/kudari-bin) | [`kudari-git`](https://aur.archlinux.org/packages/kudari-git) |
| `kudari-gnome` | [`kudari-gnome-bin`](https://aur.archlinux.org/packages/kudari-gnome-bin) | [`kudari-gnome-git`](https://aur.archlinux.org/packages/kudari-gnome-git) |
| `kudari-cosmic` | [`kudari-cosmic-bin`](https://aur.archlinux.org/packages/kudari-cosmic-bin) | [`kudari-cosmic-git`](https://aur.archlinux.org/packages/kudari-cosmic-git) |

The `-bin` packages install the latest release, as the release workflow built it. The `-git`
packages build the newest state of `main` from source.

Install one with an AUR helper such as `yay`, or with `makepkg`:

```sh
git clone https://aur.archlinux.org/kudari-bin.git
cd kudari-bin
makepkg --syncdeps --install
```

### With winget

On Windows 11, [winget](https://learn.microsoft.com/windows/package-manager/winget/) installs the
latest release from the command line:

```powershell
winget install --exact --id MarcJose.Kudari
```

Then open a new terminal, as only that one knows the command `kudari`, and start Kudari with it.
winget adds no entry to the Start menu. Before an update, quit Kudari, as Windows does not replace
the files of a running program:

```powershell
winget upgrade --exact --id MarcJose.Kudari
```

If Kudari starts when you log in, switch that off in its settings before you uninstall it, as Windows
otherwise keeps the entry for it.

### From a release

The [releases](https://github.com/MarcJose/kudari/releases) contain the source code with all
Rust crates, and a package for x86_64 built on Arch Linux. Check the download first, as
[docs/releases.md](docs/releases.md#checking-a-download) describes. The commands here are for the
latest release; for another one, put its version in their place. On Arch Linux without the AUR,
the package unpacks into the system, where pacman does not know its files:

```sh
sudo tar -x -C / -f kudari-0.11.0-x86_64-linux.tar.xz
```

For Ubuntu 26.04, Fedora 45 and openSUSE Tumbleweed, the release has packages, which the
package manager installs together with what Kudari needs:

```sh
sudo apt install ./kudari-0.11.0-x86_64-ubuntu26.04.deb
sudo dnf install ./kudari-0.11.0-x86_64-fedora45.rpm
sudo zypper install --allow-unsigned-rpm ./kudari-0.11.0-x86_64-opensuse-tumbleweed.rpm
```

For GNOME or COSMIC, put `kudari-gnome` or `kudari-cosmic` in the place of `kudari` in these names. No
distribution signs the packages: check them through `SHA256SUMS` like the other files. On other
distributions, build the source of the release as described next.

On Windows 11, the release has an MSIX package and a ZIP archive. The program in both and
the MSIX package are signed with a certificate of Kudari's own rather than one of a
certification authority. To install
the MSIX package, trust its certificate once, then open the package. Windows looks for the
certificate of a package only in the store of the computer, so one in the store of the user
does not help, and installing it there takes the rights of an administrator:

1. Open `kudari-0.11.0-x86_64-windows.cer` and choose *Install Certificate…*.
2. As the store location, choose *Local Machine*.
3. Choose *Place all certificates in the following store*, then *Browse…* and
   *Trusted People*, and finish.
4. Open `kudari-0.11.0-x86_64-windows.msix` and install it.

Or the same in a PowerShell as administrator:

```powershell
Import-Certificate -FilePath kudari-0.11.0-x86_64-windows.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
Add-AppxPackage kudari-0.11.0-x86_64-windows.msix
```

The package adds Kudari to the Start menu and the command `kudari`, for `kudari mcp`. The
ZIP archive needs no installation: unpack it and start `kudari.exe`. For `kudari mcp` from
the archive, give the agent the full path, such as `C:\Tools\Kudari\kudari mcp`, or put
its folder on the path. To update it, quit Kudari and replace its folder `kudari` with the
one from the new archive. If Kudari from the archive starts when you log in, it keeps doing
so as long as the folder stays at its place. Switch that off in its settings before you
delete the folder, as Windows otherwise keeps the entry for it.

On macOS 15 or newer with Apple silicon, open the disk image `kudari-0.11.0-aarch64-macos.dmg` and
drag Kudari into the folder *Applications*. Kudari has no certificate of Apple, so macOS refuses its
first start:

1. Open Kudari, and close the message of macOS.
2. In the system settings, open *Privacy & Security* and choose *Open Anyway* next to the line about
   Kudari.
3. Confirm it with your password.

macOS asks for that again after an update. If it asks whether Kudari may use your documents or the
camera, a program in one of the terminals wants to do that. For `kudari mcp`, give the agent the path
`/Applications/Kudari.app/Contents/MacOS/kudari mcp`.

### From source

Kudari needs Rust 1.100 or newer, CMake, Qt 6, KDE Frameworks 6.16 or newer, and Layer
Shell Qt 6.6 or newer and KWayland, which come with Plasma 6.6. On Arch Linux, these are

```sh
sudo pacman -S --needed rust cmake lld $(grep -v '^#' .github/arch-packages.txt)
```

and other distributions name the packages similarly. Then build and install, here into
`~/.local`:

```sh
cmake -B build -DCMAKE_INSTALL_PREFIX=~/.local
cmake --build build
cmake --install build
```

With KDocTools installed, this also builds the man page. Use `/usr` as the prefix to install
for all users. With `lld` installed, the build links with it. Otherwise, it uses `ld.gold`
or `mold`, and warns with `ld.gold`, which cannot pack relative relocations.

The interfaces for GNOME and COSMIC need neither CMake nor Qt nor KDE Frameworks, only Rust, a C
compiler, `pkgconf` and a few libraries: GTK 4.16 and `libadwaita` 1.6 or newer for GNOME, `libxkbcommon`
for COSMIC. Here for GNOME; for COSMIC, put `cosmic` in the place of `gnome`:

```sh
(cd crates/gnome && CARGO_TARGET_DIR=target cargo build --release --locked)
tools/install-interface.sh gnome crates/gnome/target/release/kudari-gnome ~/.local
```

On a Mac with Apple silicon, `Kudari.app` needs only Rust and the command line tools of Xcode, and
macOS starts one that you built yourself without a question:

```sh
tools/macos_package.py dist
open dist/kudari-*-aarch64-macos.dmg
```

### The first start

Kudari starts hidden, ideally together with Plasma. Press F12 to bring it down. The first
start asks which shortcut to use, whether Kudari is to start when you log in, and whether to
take over the settings of Yakuake and Konsole, which it only reads. Everything else is in the
settings, behind the menu button in the bar at the bottom, and `man kudari` describes the command
line, the D-Bus interface and the files.

On GNOME, an extension for GNOME Shell takes the key and brings the window down from the top of the
screen, as GNOME lets no program do that. It comes with the package, and the first start offers to turn
it on. GNOME finds it at the next login, so log out once after installing the package. Until then, the
window is one like those of other programs. `man kudari-gnome` describes the command line and the files.

On COSMIC, the start from the menu of programs opens the window, as COSMIC knows no shortcut for
Kudari yet. The first start asks for one. `man kudari-cosmic` describes its command line and files.

Both begin with the settings of `kudari` if you used that before. From then on, each has its own.

On macOS, Kudari has its icon in the menu bar instead of the Dock. On most keyboards of a Mac, F12
works only together with the `fn` key, so the first start offers to pick another shortcut.

## Documentation

The [website](https://marcjose.github.io/kudari/) has the guide and the pictures as well.

- [docs/usage.md](docs/usage.md): settings, coming from Yakuake, AI agents, scripts and security
  settings
- [CHANGELOG.md](CHANGELOG.md): what changed in each release
- [BENCHMARK.md](BENCHMARK.md): speed, processor time and memory next to other terminals
- [CONTRIBUTING.md](CONTRIBUTING.md): building, testing and submitting changes
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md): how to treat each other
- [SECURITY.md](SECURITY.md): reporting vulnerabilities privately
- [ACCESSIBILITY.md](ACCESSIBILITY.md): what works with the keyboard and screen readers, what
  does not yet, and reporting a barrier
- [docs/releases.md](docs/releases.md): what a release contains, and how to check and rebuild it
- [RELEASING.md](RELEASING.md): how the maintainers make a release

## License

MIT, see [LICENSE](LICENSE). The copyright of each file is in its header or in
`REUSE.toml`. `tests/gui/fake-input.xml` is KWin's protocol and stays under
LGPL-2.1-or-later, and `tests/gui/virtual-keyboard-unstable-v1.xml` is that of the virtual
keyboard, under MIT. `THIRD_PARTY_LICENSES` lists the Rust crates in the binary with their
licenses, among them `alacritty_terminal` under Apache-2.0. Kudari links Qt and KDE
Frameworks dynamically, and they keep their own licenses.

Kudari grew out of Yakuake and takes ideas from Konsole, and it needs neither of them. It
contains no code, texts, translations or graphics of theirs. A few short
labels, such as "Help" or "Enlarge Font", read the same, and the settings and the D-Bus
interface stay compatible with Yakuake. `AUTHORS` and the About dialog thank both projects.
