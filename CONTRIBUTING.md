# Contributing to Kudari

Thank you for helping. Bug reports, ideas, translations and code are all welcome. Everyone
taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). Security problems go through
[SECURITY.md](SECURITY.md), not public issues.

## Issues

Bugs, ideas and barriers go into the [issues](https://github.com/MarcJose/kudari/issues/new/choose),
each with its form: Bug for something that goes wrong, Idea for something new, and
Accessibility barrier for anything that keeps you from using Kudari with the keyboard or
assistive technology. The Bug form asks for the version (`kudari --version`), the system,
where Kudari came from and the steps that show the problem; the Plasma and Qt versions help
under More details. Kudari shows its messages when you start it from another
terminal with `QT_LOGGING_RULES='*.warning=true'`. When a terminal stops after an internal
error, a line that starts with `Kudari` and the version names the place in the code: under
Plasma in the journal of the session (`journalctl --user -b | grep 'Kudari .*: panic'`),
under Windows in `%LOCALAPPDATA%\Kudari\panics.log`. For a larger change, open an Idea
first, so that you can agree on the way before you spend time on it.

## Setting up

Kudari builds on Linux with Rust, Qt 6 and KDE Frameworks 6. `.github/arch-packages.txt`
lists the packages the CI installs on Arch Linux, and other distributions name them
similarly. `README.md` shows the command for Arch. The interfaces for COSMIC and GNOME
need only those in `.github/arch-packages-cosmic.txt` and `.github/arch-packages-gnome.txt`. With `lld` installed, the build links
with it. `tests/check.py` needs some tools more: [Vale](https://vale.sh) for the English
of the texts, `namcap` for the packages of the AUR, `g++` for the warnings of the C++ code,
`makepkg` of pacman for their `.SRCINFO`, `qmllint` of Qt for the QML, `checkXML6` of
KDocTools with `xsltproc` for the man page, PyYAML for the rights of the workflows, and
`markdown-it-py` for the website. With Qt Shader Tools installed, it also checks the baked shaders. On Arch: `sudo pacman -S
--needed vale namcap gcc libxslt python-yaml python-markdown-it-py qt6-shadertools`. On Windows, `tests/check.py`
runs what works there: the version, the generated files, the translations, the rights of
the workflows, formatting, the lints and unit tests of the core and the Windows front end,
the shaders where Qt Shader Tools are installed, and the prose. Besides Vale and PyYAML, it
needs what building the Windows front end needs, as described below.

The GUI test needs KWin, `qdbus6` of the Qt tools, `wayland-scanner`, a C compiler,
`dbus-run-session` and the font Source Code Pro in the OpenType format. On Arch: `sudo pacman
-S --needed kwin qt6-tools dbus wayland gcc adobe-source-code-pro-fonts`.

For development, Cargo builds and runs Kudari directly. If the source lies in a synced
folder, keep the build output out of it:

```sh
export CARGO_TARGET_DIR=~/.cache/kudari-target
cargo run
```

The window starts hidden. F12 brings it down, and starting the binary a second time toggles
the running instance. Translations, icons, notifications and the D-Bus service need an
installation, as `README.md` describes.

Turn on the Git hooks once, so the checks run before each commit and push:

```sh
git config core.hooksPath .githooks
```

## Making a change

- **Tests.** `tests/check.py` has to pass: formatting, clippy and C++ warnings, unit tests,
  translations, licenses and the version. New behavior gets a unit test, or a check in the
  GUI test `tests/gui/run.sh` when it needs the window. Coverage of the Rust code stays at
  90 % or more, as `tools/coverage.sh` measures it.
- **Code.** `cargo fmt` formats, and clippy and the C++ compiler run with warnings as errors.
  Code, comments and commit messages are in English. Comments say why, not what. What other
  modules use has a comment for `rustdoc` (`///`) where its name does not say it all, and each
  module begins with what it is for (`//!`). Links in them such as `` [`Settings`] `` have to lead
  somewhere, which `cargo doc` checks. Vale checks the English of the documentation, the man page
  and the comments, those for `rustdoc` as well, against the Google developer documentation style,
  with the exceptions in `.vale.ini`. Words of the project that it does not know go into
  `.vale/styles/config/vocabularies/Kudari/accept.txt`.
- **Layout.** What depends on no user interface and no platform belongs in `crates/core`.
  What needs Qt but not KDE, such as the terminal item and the controller, belongs in
  `crates/qt`, and the package at the root is the KDE front end. The core reaches the clipboard,
  the theme, the screens and other services of the platform through the traits in
  `crates/core/src/services.rs`, and `crates/qt` reaches the menus, actions and questions of
  KDE through `crates/qt/src/frontend.rs`, and `src/plasma.rs` implements both. What it asks of
  the operating system, such as the programs in a terminal, goes through
  `crates/core/src/process.rs`. The core builds and passes its tests on Windows too, which
  the CI checks. The Windows front end in `crates/windows` implements the same traits in
  `crates/windows/src/frontend.rs`, with its bridge to Windows in `crates/windows/cpp/`;
  `crates/console` is `kudari.com`, the console program beside it. `third_party/` holds
  patched copies of `alacritty_terminal` and `vte`, as its README explains.
  `docs/architecture.md` describes the layout and how it came about.
- **User interface.** Kudari follows KDE's Human Interface Guidelines and builds its
  interface in QML and Kirigami. It reaches KDE Frameworks without Rust bindings through
  `cpp/`, and plain Qt through `crates/qt/cpp/`. Other front ends share the terminal pane in
  `crates/qt/qml/`, so it uses no Kirigami and takes its colors and spacing from
  `PaneTheme`. Its settings pages import `qrc:/qml/form`, which each front end fills from
  `qml/form` or `crates/windows/qml/form`: a change to a part of the forms needs both.
- **Accessibility.** Every control has a name for screen readers, and every action works
  from the keyboard. [ACCESSIBILITY.md](ACCESSIBILITY.md) says what to check before a pull
  request.
- **Texts.** Every text the user sees is translatable and needs a translation in every
  language under `po/`, and `tools/translations.py` shows what is missing. If you cannot
  translate a new text, say so in the pull request, and the maintainer adds the translations
  before the merge.
- **Generated files.** `tools/box_drawing.py` writes the tables in
  `crates/core/src/linedraw.rs`, and `tools/third_party_licenses.py` writes
  `THIRD_PARTY_LICENSES` and the files beside it, such as `THIRD_PARTY_LICENSES-windows`, when
  the crates change.
  `tools/shaders.py` bakes the shaders in `crates/qt/shaders` into their `.qsb` files after a
  change, with Qt Shader Tools. `tools/icons.py` renders the icon,
  `data/icons/io.github.marcjose.kudari.svg`, into the files Windows and macOS need, with
  `rsvg-convert` of `librsvg`; run it after a change of the SVG, as no check compares them.
  KDE installs the SVG and its symbolic variant itself.
  `tools/screenshots.sh` takes the screenshots of the KDE version in `docs/screenshots`,
  from a build with `--features test-hooks`. `tests/macos/gui.py` takes
  those of macOS, and those of Windows need taking by hand.
- **Website.** `tools/website.py` builds it from `README.md`, `docs/usage.md` and
  `ACCESSIBILITY.md`, with the look in `website/`, and each change on `main` publishes it. To
  look at it: `tools/website.py site && python3 -m http.server --directory site`.
- **Dependencies.** A new crate needs a good reason. `cargo deny check` allows only the
  licenses listed in `deny.toml` and crates from crates.io.

## The checks

```sh
tests/check.py                                   # translations, formatting, lints, prose, unit tests
cargo doc --no-deps --document-private-items --open  # the documentation of the code, in the browser
cargo build --features test-hooks && tests/gui/run.sh
tests/gui/other-desktops.sh                      # the same build on desktops other than Plasma
cargo build --manifest-path crates/cosmic/Cargo.toml && tests/gui/cosmic.py  # the interface for COSMIC
cargo build --manifest-path crates/gnome/Cargo.toml && tests/gui/gnome.py  # the interface for GNOME
cargo build --manifest-path crates/macos/Cargo.toml && tests/macos/gui.py  # the interface for macOS, on a Mac
tools/macos_package.py dist && tests/macos/package.sh dist unpacked  # its packages, on a Mac
tools/coverage.sh --html                         # coverage of the unit, GUI and Windows tests together
tools/sanitize.sh                                # the GUI test with the C++ under ASan and UBSan
cargo clippy -p kudari-core --all-targets --target x86_64-pc-windows-gnu  # the core on Windows,
                                                 # after rustup target add x86_64-pc-windows-gnu
cargo build -p kudari-windows && tests/windows/run.py  # the Windows front end, without a screen
tools/windows-package.ps1 -Out dist && tests/windows/package.ps1 dist  # the packages, on Windows
tests/windows/gui.ps1 path\to\kudari.exe  # the window, on a Windows desktop
tests/windows/winui.ps1 path\to\kudari-winui.exe  # the same for the draft with WinUI 3
tests/windows/bench.ps1 -Program path\to\kudari.exe  # start, waiting, memory, output through ConPTY
tools/security.py                                # secrets, dependencies, workflows
tools/fuzz.sh [--seconds N] [TARGET...]          # coverage-guided fuzzing of the parsers, on nightly
tools/bench.sh                                   # speed of output and drawing, against other terminals
tools/bench.sh --scenarios                       # start, showing, waiting and memory of Kudari
tools/bench.sh --perf                            # the same loads under perf, with a profile of each
tools/bench.sh --qml-profile --binary PATH       # what QML does in the loads, with qmlprofiler
tools/qml-compiler.py                            # the QML that the QML compiler leaves to the interpreter
tools/bench.sh --rev main --binary new=PATH      # two builds of Kudari in the same runs, with a verdict
cargo bench -p kudari-core --bench core          # scanner, parser and frames alone, without a window
cargo bench -p kudari-core --bench allocations   # the allocations of the same frames and cases
tools/bench-compare.py                           # the core benchmark, main against the working tree
```

`tools/bench.sh` measures Kudari as a whole in a virtual KWin, next to other terminals.
To compare a change with what came before, give `tools/bench.sh` both builds. Each
`--binary NAME=PATH` and each `--rev [NAME=]REV` runs as a terminal of its own in the same
runs. A `--rev` is built in a worktree under `~/.cache` and kept for the next time:

```sh
tools/bench.sh --rev main --binary new=target/release/kudari --runs 10
```

The report compares each build with the first, load by load. It gives the time and the CPU
time, their ratio, a bootstrap interval of the ratio, and a verdict. A build is faster or
slower only where the interval leaves out 1; a difference of a few percent needs ten runs or
more. A verdict is about the two builds, not always about the change: where the code lies in
the program alone can move a load by five percent, even between builds whose code differs
only outside it. Check a gain of the parser or the drawing with the instructions that
`tools/bench-compare.py` counts, which the layout does not change.

`tools/bench.sh --scenarios` measures Kudari alone, in the same virtual KWin, when it is not
taking in output:
- how long it takes to start, with the phases it marks itself with `KUDARI_TIMING=1`;
- how long it takes to show its window;
- how long a second start and `--version` take;
- its CPU time, how often it wakes and its frames while it waits: shown, hidden, with a
  blinking or fading cursor, and with output in a tab in the background;
- its memory with 1, 5 and 10 tabs, with the window hidden and after closing the tabs, also
  on the graphics card as the DRM devices tell it (not when it draws in software);
- what a full history of 20000 lines adds, per 1000 lines and per cell;
- what a window gives back when it has been hidden long enough to give up its graphics
  (`KUDARI_RELEASE_HIDDEN_MS`, here 2 s, stands in for the setting), and how long its first
  frame takes after that.

Run it with `--scale 2` as well to see what a HiDPI screen adds.

`cargo bench -p kudari-core --bench core` measures the parts without a window: the scanner of
the marks and the parser of the emulator over the same loads, and the paints of a frame for
a few kinds of screen, and smaller cases one by one: the words for the numbers of links, a link
and a color under the mouse, box drawing, keys, a search through a long history, the copy as
HTML and the wrapping on a resize. It takes seconds and needs no KWin, so a change to one of
those parts can be measured before and after at once; `-- throughput`, `-- frame`, `-- cases`
and `-- --runs N` choose. `-- pty`, only when named and on Unix, runs a real session with its
PTY instead, to the answer of the terminal after the last byte, while a thread holds the lock
of the terminal 0, 1, 5 or 10 ms of every frame as drawing does: what holding the lock costs
the output, without a window. It needs python3 and takes a minute or more. `--bench allocations` counts the allocations of the same frames and
cases; counting needs an allocator of its own, which would make the times wrong, so it is a
benchmark of its own. Benchmarks build with thin LTO, so that their times do not depend on
the other code in them. Compare figures only from the same computer.

On Linux, the core benchmark also counts the instructions of each figure, which vary far
less than times: by less than a hundredth of a percent for a frame. `tools/bench-compare.py`
builds the core benchmark of a commit, the merge base with `origin/main` by default, and of
the working tree, runs both in turn and marks what changed: instructions by more than half a
percent, or times by more than five where nothing could be counted. A change to the drawing,
the parser or the scanner shows there in a minute, before a run of `tools/bench.sh`.

A build with the feature `stats` counts what Kudari does: how often the PTY thread wakes it,
refreshes and paints of each terminal, the wait for and the hold of the lock of a terminal,
the wait in the queue of the Qt thread, the build and draw of a frame, and the path of a
key: from its press to its bytes written, the output read, the refresh and the paint of its
lines, one key at a time, with only the times and nothing of what was typed. With
`KUDARI_STATS=1` it writes them to stderr once a second, or every `KUDARI_STATS_MS`
milliseconds. `tools/bench.sh` sets both, so that the report of a build made with
`cargo build --release --features stats`, given with `--binary target/release/kudari`, shows what Kudari counted during each load. The test
build has them as well: the GUI test reads them over D-Bus to check that nothing is painted
while nothing happens, and waits with them until Kudari has settled. Without the feature,
nothing is counted.

### Profiling

To see where the time goes, build Kudari with the profile `profiling`. It is the release
build with the lines of the code in its symbols and with frame pointers, so that `perf` can
follow the calls through Rust and Qt. It goes to a directory of its own, because the flags
differ:

```sh
RUSTFLAGS="-C force-frame-pointers=yes" CXXFLAGS=-fno-omit-frame-pointer \
    CARGO_TARGET_DIR=~/.cache/kudari-profiling cargo build --profile profiling
tools/bench.sh --binary ~/.cache/kudari-profiling/profiling/kudari --perf --runs 1 --warmup 0 kudari
```

With `--perf`, `tools/bench.sh` starts Kudari under `perf record`, which samples the cycles
and calls in user space only. `perf` is the parent of Kudari, so this needs neither the rights
to trace another process nor a lower `perf_event_paranoid` than 2. The data is kept, and the
report ends with a command of `perf report` for each load, which shows only the time of that
load:

```sh
perf report -i …/perf-kudari-1.data --time 56091.98,56092.69 --sort comm,dso,sym
perf report -i …/perf-kudari-1.data --time 56091.98,56092.69 --comm 'PTY reader' --no-children
```

The threads to look at are `PTY reader` (the parser), `QSGRenderThread` (drawing),
`Thread (pooled)` and `main`. The functions of Kudari, `alacritty_terminal` and `vte` all have
their names. Frames of the libraries of the system, such as `libc` and Qt, show as
`[unknown]` without their debug information. With `DEBUGINFOD_URLS` set, `perf` fetches it; it
then sends the build IDs of those libraries to that server. Under `perf`, the build of
`profiling` takes in output within a few percent of a release build. A build of `profiling`
must never be published.

`--call-graph fp` keeps only the addresses of the calls. `--call-graph dwarf` would copy
pieces of the stack into the data, and with them what the terminal showed; the loads of the
bench are made up, but keep that in mind for anything else. For memory, `heaptrack` runs
Kudari the same way: `heaptrack ~/.cache/kudari-profiling/profiling/kudari`.

What QML does, its bindings, signal handlers and functions, `perf` does not name. For that,
build Kudari with the feature `qml-profile`, which turns on the debug service of QML:

```sh
CARGO_TARGET_DIR=~/.cache/kudari-qml cargo build --release --features qml-profile,stats
tools/bench.sh --binary ~/.cache/kudari-qml/release/kudari --qml-profile --runs 1 --warmup 0 kudari
```

With `--qml-profile`, `tools/bench.sh` starts Kudari under `qmlprofiler`, which talks to it over
a local socket, and the report sums up the costliest bindings, signal handlers and functions of
all runs. The traces stay with the data of the bench and open in Qt Creator as well. A client
of the debug service can run code in Kudari: a build with `qml-profile` must never be
published, and `tools/dist.sh` refuses one. Such a build also quits on `SIGTERM` through its
event loop and tears its QML down, as `qmlprofiler` gets nothing from a program that ends
otherwise. With `stats`, the counters of the bench add how often the cursor moved for QML and
how often the input method asked for it.

`tools/qml-compiler.py` counts for each QML file the bindings and functions that the QML
compiler does not turn into C++, and `--list` names them: compare it before and after a
change of the QML. It reads them from a build in the target directory, so build first.

On Windows, `tools/windows-package.ps1` builds the Windows front end and packs it, as the
release workflow does. It needs PowerShell 7, Git, Rust, Python, the Visual Studio Build
Tools with the C++ tools and the Windows SDK, and Qt for MSVC:

```powershell
winget install Microsoft.PowerShell
winget install Git.Git
winget install Rustlang.Rustup
winget install Python.Python.3.13
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
# aqtinstall reads the downloads of Qt from 6.11 on from this commit on, not yet in a release
python -m pip install "aqtinstall @ git+https://github.com/miurahr/aqtinstall@4c759852b1108cc801d8e24979136b895b5155d4"
python -m aqt install-qt windows desktop 6.12.1 win64_msvc2022_64 --outputdir C:\Qt
# in every new shell, in pwsh:
$env:QMAKE = 'C:\Qt\6.12.1\msvc2022_64\bin\qmake.exe'
$env:Path = "C:\Qt\6.12.1\msvc2022_64\bin;$env:Path"
```

Without `-Certificate`, the script signs with a throwaway certificate. For packages like
those of a release, it takes the real one, with its password in the environment:
`$env:KUDARI_CERTIFICATE_PASSWORD = Get-Content password.txt` and then
`tools/windows-package.ps1 -Out dist -Certificate signing.pfx -Timestamp`.
`tests/windows/package.ps1` installs the package and removes it again. It needs an
administrator shell because it trusts the certificate for the whole computer, and it also
removes an installed Kudari, so it belongs in a virtual machine. `tests/windows/gui.ps1`
needs a desktop session and no other running Kudari. It starts the program with a
configuration of its own and in English, and drives it through UI Automation.

`tools/translations.py` compares the translatable texts in the code with `po/` and shows per
language which texts have a translation, which miss one or have a fuzzy one, and which
entries the code no longer uses.
`--verbose` names every gap, `--prune` removes unused entries. `tests/check.py` runs it with
`--check --strict`: every text needs a translation in every language, and unused entries and
calls whose text it cannot read fail as well. Without `--strict`, it only reports gaps in
single languages.

`tests/gui/run.sh` runs Kudari in a virtual KWin on a private D-Bus session and drives it
with real input. It touches neither the desktop nor your configuration. The `test-hooks`
feature adds the D-Bus object it needs and must stay off in normal builds.
Its mouse goes to places by name: `mouse click Height-field` asks Kudari where the element with
that `objectName`, or the button with that text, is in its window, and KWin where the window is.
`mouse click 8,0` goes to a cell of the terminal. An element that a check needs gets an
`objectName`, so that no check depends on a margin or a font.
What depends on the desktop is in a file of `tests/gui/desktops`: how it starts, takes input and
tells where a window is. `KUDARI_GUI_DESKTOP=sway tests/gui/run.sh` runs the same checks in Sway,
without those for what only Plasma has. A new desktop needs such a file.

`tests/gui/other-desktops.sh` starts the same build in Sway, niri, Hyprland and labwc, which
have the layer shell, and in Weston, which lacks it, each without a screen. Kudari has to start
there, say what is missing, open and close its window when it is started again, get the
keyboard from the program that had it, follow the mouse, open on the screen in use, open
with the key of the line that the welcome shows, follow the colors and the font of the
desktop, and blur what is behind it on niri and Hyprland. The last needs a graphics card, so the CI leaves it out. To check only some of them,
name them after the program:
`tests/gui/other-desktops.sh path/to/kudari sway`.

`tests/gui/cosmic.py` runs the interface for COSMIC in its compositor, also without a screen. It
needs no hooks: it finds everything as a screen reader does, so a control without a name, a role or
a place makes it fail as well. Its parts run side by side, each on a desktop of its own. To run only
some of them, name them after the program: `tests/gui/cosmic.py path/to/kudari-cosmic menus`. With
`KUDARI_GUI_KEEP=/a/directory`, pictures and logs stay there, also one of each check that failed.

`tests/gui/gnome.py` does the same for GNOME, in a GNOME Shell without a screen, and also tests the
extension. With an installed program, as `tests/gui/gnome.py /usr/bin/kudari-gnome`, it takes the
extension of that package: this way, each `.deb` and `.rpm` package has to pass it in its own
distribution. What both do is in `tests/gui/shared.py`: most parts are the same, as Kudari works the same
everywhere. A new desktop needs a class that starts it, presses keys, clicks and takes pictures, and
the parts for what only it has. Chinese comes from a small input method of the test: `compose.py` for
IBus on GNOME, and `compose.c` for COSMIC.

`tests/macos/gui.py` runs the interface for macOS on a Mac. It uses the real keyboard and mouse of the
Mac, so leave both alone meanwhile; your settings stay as they are. macOS has to allow the terminal
that you start it from to control the computer, under Privacy & Security → Accessibility. It finds
everything as VoiceOver does, through the small program `tests/macos/hands.m`, and also takes names of
parts and `KUDARI_GUI_KEEP`. The CI keeps its pictures and logs as `gui-macos`.

`tests/check.py` builds the lints and the unit tests with the feature `test-hooks`, as the
GUI test does, so that the build scripts of cxx-qt run once for all three; the CI job
`build` builds without it, as the release does. After the Rust checks, those of the C++,
the QML, the prose and the man page run side by side.

A cache of compiled crates saves time after `cargo clean` or in a new target directory:
with `sccache` installed, `export RUSTC_WRAPPER=sccache` uses it for Rust and the `cc`
crate for the C++. Keep its cache on your own disk; a cache shared with others could hand
you object files that someone else compiled.

`tools/coverage.sh` measures with `cargo-llvm-cov` which lines of the Rust code the unit
tests, the GUI test and the smoke test of the Windows front end run, taken together. It does not measure the C++ bridge and QML. The CI
shows the table in the summary of the run, attaches the HTML report, and fails if the
coverage drops below 90 %.

`tests/windows/bench.ps1` measures the Windows front end in a desktop session: its start
and a second start that shows the window again, what it takes while it waits, its memory,
and the loads of `tools/bench.sh` as they come through ConPTY. The console host answers
queries such as that of the cursor itself, so a load ends with a copy to the clipboard after
it, and the console host does much of the work of each load. Compare a change only with
runs on the same computer, before and after.

`tools/sanitize.sh` builds Kudari with AddressSanitizer and UndefinedBehaviorSanitizer for
its C++, the bridges to Qt and KDE and the code that cxx-qt makes, and runs the GUI test
with it. An access outside of memory, a use after free or undefined behaviour ends Kudari
with a report of where it happened, which fails the test; the report is in the log of the
instance that ended. Run it before you change the C++ of drawing (images, textures, the
pieces for the graphics card) and before a release. The Rust code is not instrumented, the
build has a directory of its own and is never one to hand out.

`tools/security.py` runs the checks of the security workflow: `gitleaks` and `trufflehog`
look for secrets in the whole history, `cargo-deny` and `osv-scanner` for vulnerable or
malicious crates, unwanted licenses and crates from elsewhere than crates.io, and
`actionlint` and `zizmor` for mistakes and weak spots in the workflows, and `shellcheck` for
the shell scripts. It skips tools that
are not installed and names them at the end. The workflow also runs weekly, so that it finds
new advisories without a push. Dependabot proposes updates only a week after their release,
which keeps out most malicious versions. Security fixes come at once.

The Scorecard workflow lets [OpenSSF Scorecard](https://scorecard.dev) rate how the project
guards its supply chain, after each push to main and weekly. It publishes the score for the
badge in the README and lists each finding under code scanning in the Security tab of the
repository. The service accepts the result only from a workflow that keeps to its rules,
which the comment at the top of `scorecard.yml` names: keep to them when you change it.

With the Git hooks turned on, the quick checks run before a commit: secrets in the staged
changes with `gitleaks`, formatting, translations, generated tables, the third-party
licenses, and the license headers with `reuse`. Without `gitleaks` or `reuse`, the hook
skips their checks. Before a push, `tests/check.py` and `tools/security.py` run, and the CI
takes over the GUI test. The push hook builds in `$XDG_CACHE_HOME/kudari-target`, by default
`~/.cache/kudari-target`, unless `CARGO_TARGET_DIR` says otherwise. `--no-verify` skips
them once.

## Translations

Kudari has translations for the official languages of the European Union. Those other than
German and British English were made by machine, as the top of each file in `po/` says. If
you speak one of these languages, please correct what reads wrong:

- **The texts of the program** are in `po/<language>/kudari.po`, a file that editors such as
  Lokalize and Poedit open. Keep places such as `%1`, and tags such as `<warning>`.
- **The starter and the notifications of Plasma** have theirs in
  `data/io.github.marcjose.kudari.desktop.in` and `data/kudari.notifyrc`.

Once you have read a whole file, replace the note at its top with your name. Texts that
another language lacks appear in English.

For another language, copy a file of `po/` to a directory with the code of the language, and
change its header. `tools/translations.py --verbose` names what is missing.

## Commits and pull requests

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org), because
`tools/release.py` makes the changelog and the next version from them:

```
type(scope): what the change does, in the present tense

Why it is needed, and what a reviewer should know.
```

The types are `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`,
`style` and `revert`. The scope is optional and in lower case, such as `tabs` or `dbus`. A `!`
after the type or scope marks a change that breaks settings, the D-Bus interface or the
command line. All but `test`, `ci`, `chore` and `style` appear in the changelog. The subject
has at most 100 characters.

The title of a pull request follows the same form, since it becomes the commit when the
maintainer squashes the pull request. A workflow checks the title and every commit, and the
commit-msg hook does the same locally. Keep a pull request to one topic, and describe how you tested it.
If it settles an issue, write `Closes #N` in its description, or `Fixes #N` for a bug, so
that the merge closes the issue. The same workflow checks the name of the branch, its base
and the sign-off; `dependency-review` stops a pull request that brings in a vulnerable
crate or an unwanted license.

While a pull request is a draft, only the quick workflows run. The builds and the tests of all
desktops start once you mark it as ready for review, and then with every push. To run them for a
draft: `gh workflow run ci.yml --ref <branch>`.

Branch off `main` and open the pull request against it. Start the name of the branch with
`feature/`, `fix/`, `hotfix/`, `perf/`, `refactor/`, `docs/`, `test/`, `build/`, `ci/` or
`chore/` (`feature/`, not `feat/`), in lower case, such as `fix/short-name` or
`feature/123-short-name`. Sign off every commit with
`git commit -s`, which certifies the [Developer Certificate of Origin](https://developercertificate.org),
and sign it with your key: `main` takes signed commits only.

## Licenses

Kudari is under the [MIT license](LICENSE). By contributing, you agree to publish your
contribution under it. Every new file starts with an SPDX header naming you and the license,
as the existing files do, or has an entry in `REUSE.toml`. `reuse lint` checks that, in
the commit hook when `reuse` is installed; the CI does not, so install it.

Please contribute only work you may publish under MIT. In particular, Kudari contains no
code of Yakuake or Konsole, which are under the GPL: their behavior may serve as a
reference, but do not copy their code.

## Releases

The maintainers release Kudari as [RELEASING.md](RELEASING.md) describes.
