# Changelog

All notable changes to Kudari. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
After 0.2.0, `tools/release.py` writes each section from the [Conventional Commits](https://www.conventionalcommits.org) since the previous release.

## [0.11.0] - 2026-12-23

Kudari comes to macOS, and Windows and macOS catch up with what Kudari does on Linux.

### Features

- Kudari runs on macOS 15 or newer with Apple silicon, as `Kudari.app` with the controls of macOS.
  It slides down below the menu bar with F12 or a shortcut of your choice, and its icon is in the
  menu bar instead of the Dock. It follows the colors and the accent of macOS, light or dark, with
  a blur behind the terminals.
- On macOS, it does what it does on the other desktops: tabs and split terminals, the search, the
  settings with their search, notifications, the start at login, printing, files and text to drop
  and drag, VoiceOver, and AI agents once the user allows them. The usual shortcuts of a Mac work,
  such as `⌘T`, `⌘C` and `⌘1`. As Kudari has no certificate of Apple, macOS asks before the first
  start; the README tells how to allow it.
- Scripts use Kudari on Windows and macOS with `kudari call`, which has the methods that D-Bus has
  on Linux: they open sessions, split terminals and name tabs. Running commands stays off until the
  user allows it in the settings.
- On Linux and macOS, "New Session With" offers the installed shells, and the settings choose the one
  for new terminals. Without a choice, that stays the login shell.
- Konsole's `.keytab` files work on Windows and macOS as well.
- On Windows, the icon in the tray has the main menu, and its hint names the shortcut that opens the
  window.
- While a program such as an editor has the mouse, the context menu tells to hold Shift to select
  text. "Copy" was disabled there, and nothing said why.

### Fixed

- The paths of dropped files are quoted as `nu`, `csh` and `tcsh` read them. There, a file with a
  crafted name could run a command.
- Output that scrolls a part of the screen no longer moves the view while you read the history.
- The search finds what a program wrote over the second half of a wide character.
- A program can no longer fill the memory through a single cell of the terminal.
- On COSMIC, the terminal gets the keyboard back as the settings close.
- GNOME and COSMIC no longer show the settings for drawing on the graphics card and for the hinting
  of fonts, as they do nothing there.

### Development

- The core tells the programs of a terminal on macOS, and what the desktops share moved into it:
  the access of AI agents, the methods for scripts, and the choice of the shell.
- The CI builds Kudari for macOS, uses the program from the package on a Mac, and makes its disk
  image and ZIP archive.
- A clean build compiles more of the QML ahead of time, as the types of the module are there first.

## [0.10.0] - 2026-12-22

Kudari comes to GNOME and COSMIC, each with an interface of its own in the controls of that
desktop, and to Sway, Hyprland and niri.

### Features

- `kudari-gnome` is Kudari for GNOME, with the controls of GNOME and without Qt. It slides down
  from the top of the screen with F12 through an extension of its own, which the package brings
  along, and follows the colors, fonts and text size of GNOME.
- `kudari-cosmic` is Kudari for COSMIC, with the controls of COSMIC and without Qt. It follows
  the theme of COSMIC, with its blur, and takes a shortcut that works from anywhere.
- Both do what Kudari does on Plasma: tabs and split terminals, the search, the settings with
  their search, files and text to drop and drag, notifications, the tray, autostart, printing,
  AI agents once the user allows them, screen readers, the D-Bus interface for scripts, key
  tables, and the import of the settings of Yakuake. The manual says what a desktop lacks.
- On Sway, Hyprland and niri, Kudari takes the look of the desktop: its colors, accent and fonts,
  as `xdg-desktop-portal` tells them. It opens on the screen in use, and the first start shows
  the line that gives Kudari a key in the configuration of the desktop. The blur is in the
  settings wherever the desktop has one, on niri and Hyprland too.
- On Windows, Kudari asks what to do with dropped files, as on Plasma: copy them, move them, or
  paste their paths. The files got lost before when the setting asked for it.
- On Plasma, Kudari draws no border around its window by default, as no other window of Plasma
  has a colored one. "Hide the window border" in the settings brings it back, and a saved choice
  stays as it was.

### Fixed

- A shell that fails right after it starts keeps its tab, so its error can be read and another
  tab opened. A broken WSL as the default shell on Windows closed the window at once.
- A notch of the mouse wheel scrolls by three lines again; with Qt 6.12, it scrolled by about one.
- Screen readers no longer read the whole screen aloud after a deleted letter, or whenever a
  program writes over its own line. They hear where the cursor went with output that came late.
- AI agents wait while Kudari asks the user about them, also when the question takes longer than
  a second to show.
- Dropped files that Kudari copies or moves into the directory of a terminal stay readable by the
  user alone until they are all there, and a link that someone puts in the way leads nowhere.
- With `QT_SCALE_FACTOR` set, the window keeps its size and its place in the middle of the screen.
- Kudari keeps running when "Keep the window above other windows" is switched on before the window
  first showed.
- On Sway, the window gets the keyboard as it opens, and dialogs stay above the window on Sway and
  Hyprland.
- On Windows, `kudari.com` hands on the whole exit code of `kudari.exe`.

### Development

- The drawing of a terminal is in `kudari-core`, without Qt: what a frame draws, the atlas of
  glyphs, the geometry and the badge. The fonts of a platform are behind an interface. An
  interface in plain Rust runs on the core, as those for GNOME and COSMIC do.
- `kudari-freedesktop` holds what the desktops on Linux share: the D-Bus interface for scripts,
  AI agents, the tray, and the import from Yakuake and Konsole.
- The GUI tests run on GNOME, COSMIC, Sway, niri, labwc and Weston, and the packages for
  GNOME and COSMIC are built and tested on each pull request that changes them.

## [0.9.0] - 2026-12-18

The settings have a search that forgives typing errors, on Plasma and on Windows.

### Features

- The search of the settings is the same on Plasma and Windows now. It looks through the names,
  descriptions and choices of all settings, and forgives typing errors and missing accents:
  `scrolbar` finds the scrollbar. A setting is found by its English name in every language as
  well. On Plasma, this needs Kirigami Addons 1.16 or later; before that, the field looks only
  through the titles of the pages.
- On Windows, the settings have a search field above the pages, which Ctrl+F goes to. A result
  opens its page at the setting and marks it. The actions on the page Shortcuts are found as
  well.
- On a Wayland desktop other than Plasma, the first start says what the desktop lacks and what
  to do about it, such as a key in its settings that runs `kudari`. The settings show only what
  has an effect there. Kudari still supports Plasma and Windows only.

### Fixed

- On Windows, a page of the settings that is longer than the window shows its scrollbar all the
  time, in a color that stands out. It showed only while something scrolled, and hardly then.
- Text in OpenType fonts with PostScript outlines, such as Source Code Pro, looks the same on the
  graphics card as with the processor. The edges of its letters looked different.

### Development

- What an interface for another desktop needs is in `kudari-core`, without Qt: running the
  terminals, applying settings, the input of a terminal, its search, links and text for screen
  readers, and the pages of the settings as data. A service that a desktop lacks has a
  fallback.
- The GUI test runs Kudari on two desktops other than Plasma as well, one with the layer shell
  and one without.

## [0.8.0] - 2026-12-17

Kudari speaks the 24 official languages of the European Union, and on Windows, AltGr types
every character again, such as `}` on a German keyboard.

### Features

- The window, the menus, the settings and the notifications come in the 24 official
  languages of the European Union, on Plasma and on Windows. The 22 new translations were
  made by machine, and no speaker has read them yet: corrections are welcome, and
  `CONTRIBUTING.md` says how to send them.

### Fixed

- On Windows, a key that types a character with AltGr no longer sets off a shortcut with
  Ctrl+Alt. AltGr+0 types `}` on the German and many other keyboards, where it used to set
  the size of the font back, and AltGr+S types `ś` on the Polish one, where it renamed the
  session.
- On Windows, the menus and the page Shortcuts of the settings name the keys in the language
  of Kudari, where Qt has their names. The dialog for the lines of the scrollback has its
  buttons in every language.
- On Linux, `kudari --version` and `kudari --help` work without a display.
- `kudari --author` names the author and where to report bugs.

### Distribution

- The package `kudari-git` for Arch Linux says which version of Rust it needs when the
  installed one is too old.

### Development

- `tools/translations.py` fails when a translation loses a placeholder or a tag, and when a
  language is missing from the desktop file or the notifications.

## [0.7.1] - 2026-12-15

Kudari on Windows keeps starting when you log in after an update, and on Arch Linux it
installs from the AUR.

### Fixed

- On Windows, the folder in the ZIP archive is named `kudari` in every version. With the
  version in its name, Kudari no longer started at logon after an update with winget or a
  new folder. If Kudari from an older archive starts when you log in, quit it, start the one
  from the new folder, and switch that setting off and on once.

### Distribution

- On Arch Linux, the AUR has Kudari as `kudari-bin`, the latest release, and `kudari-git`,
  the newest state of `main`.
- The manifests for winget use the schema 1.28, and the tool that writes them checks that the
  archive holds the program they name.
- Software centers link the page of each release.

### Documentation

- `RELEASING.md` guides the maintainers through a release. `docs/releases.md` keeps what a
  release contains and how to check and rebuild it.
- The README names the packages on the AUR, and says how to update Kudari from the ZIP
  archive.

### Development

- The test of the release tool leaves the index of a linked worktree alone.

## [0.7.0] - 2026-12-14

Screen readers read the text of a terminal and hear its new output, the menus open from the
keyboard, and frames of ordinary text take half the time to build. Programs and agents get
firmer limits, and a terminal that has printed little holds far less memory.

### Features

- A screen reader reads the lines on the screen of a terminal, with the cursor and the
  selection: Orca through AT-SPI on Plasma, Narrator and others through UI Automation on
  Windows. The terminal with the focus announces new output after a pause, line by line,
  without the echo of typed keys and without programs of the full screen.
- "Open Menu" (Ctrl+Shift+M) and "Open Tab Menu" (Ctrl+Shift+B) open the main menu and the
  menu of the active tab from the keyboard.
- A new switch, "Let programs copy to the clipboard", on the page Security of the settings:
  switched off, no program can copy with OSC 52, not even in the terminal in front. A copy
  takes at most 1 MiB.
- The question about an AI agent says that the name is the one the program gives itself,
  and whether the program was started in a terminal of Kudari, and in which tab. On Plasma
  too, it names where the program lies and warns about folders for downloads and
  temporary files.

### Security

- No program gets an answer when it asks for the clipboard, whatever the default of the
  emulator.
- `mailto` links keep only the recipients, the subject and the body, so that a link cannot
  ask the mail program to attach a file.
- Key tables load only by names that stay in their folder, also with `\`, `..` or a drive
  on Windows.
- On Windows, the agent pipe belongs to the user, also for Kudari run as administrator, and
  `kudari mcp` checks its owner before it talks to it.
- The agent server reads requests of at most 256 KiB, takes at most 16 connections at once,
  and keeps listening after errors.
- Programs can open at most 100 sessions over D-Bus or as agents, and no terminal splits
  into halves too small to use.
- `runCommand` types as the user does, shows the end of the history and types nothing into
  a locked terminal; the script learns why.

### Fixed

- A shell that cannot start says why in its area, and Kudari tries at most three times.
- A panic writes one line with the version, the place and the message; on Windows also into
  `%LOCALAPPDATA%\Kudari\panics.log`.
- A terminal that rings in a loop holds back only its own bell, not those of the others.
- On Plasma, the tooltip of the tray icon names the shortcut from the start.
- Box drawing stays inside the cells of a font zoomed far out, and blocks of an eighth no
  longer vanish there.
- Screen readers hear a name for the search field and for the part of a settings page that
  takes the focus, and on Windows for the buttons of each shortcut and the color buttons.
- On Windows, the question about an agent names the agent behind the console program
  rather than `kudari.com`, the window shows at once while "Animation effects" is off,
  tooltips wait as long as those of Windows, and the settings no longer offer to copy
  selected text automatically, as Windows has no primary selection.
- Kudari builds with KDE Frameworks 6.33.

### Performance

- Blank cells draw only their background, which halves the time to build a frame of
  ordinary text (287 µs to 158 µs at 315×93 cells). Box drawing allocates nothing (a screen
  of panels allocated 34,530 times a frame, now 16 times), and curly, dotted and dashed
  underlines draw in stretches (490 µs to 371 µs).
- On the graphics card, a frame uploads only the bands of eight lines that changed, not the
  whole screen: a typed key takes 22 % less processor time.
- Dragging a selection and scrolling draw a frame only when something moved, and a
  finished selection builds its text only where it goes into the primary selection.
- A terminal keeps a screen of history rows in reserve instead of 1,000 at once: one of
  315×93 cells that printed 100 lines holds 4.2 MB instead of 11.1 MB. The PTY is read into
  a buffer of 64 KiB that grows only under heavy output, instead of 1 MiB for each terminal.
- The Qt thread wakes only for agents that leave the session bus, not for every connection
  that ends.
- On Windows, a typed key shows one refresh earlier (31 ms instead of 45 ms from key to
  screen at 60 Hz), a second start shows or hides the window before Qt starts (28 ms
  instead of 42 ms), and the window of the settings is made only when it opens: 16 MB less
  private memory.
- The program is 326 KiB smaller with packed relocations, and 144 KiB smaller with only the
  parts of `zbus` that Kudari uses.

### Distribution

- The release archive builds its C++ with the hardening flags of Arch, and the Windows
  package with Control Flow Guard.
- The Windows package leaves out the plugins, the style, the image formats and the runtime
  libraries that Kudari never loads, 2.8 MB in all.
- Kudari links only the libraries of KDE that it uses, and the .deb and .rpm no longer need
  KJobWidgets to build.

### Documentation

- `BENCHMARK.md` measures 0.7.0, and `docs/usage.md` describes the features that no
  document mentioned before.
- The documents agree with the code again, from the guide for contributors to the man page.

### Development

- Bugs and ideas are tracked as issues on GitHub.
- The checks, the smoke test on Windows, the shaders, the report of the QML compiler and the
  test certificate are Python scripts that run on Linux and Windows.
- The parsers of foreign input are fuzzed with cargo-fuzz.
- GUI tests wait for what they check instead of a fixed time.

## [0.6.0] - 2026-12-10

Kudari can start when you log in and can stay open behind other windows, screen readers
get plain names for every control, and Ubuntu, Fedora and openSUSE get packages of their
own.

### Features

- A new switch, "Start Kudari when you log in", on the page Behavior of the settings. The
  first start asks the same, switched on. On Plasma, it is the entry that System Settings
  shows under Autostart; on Windows, the package has a startup task, and the ZIP archive
  uses the list of the user under Run. Where Windows or a policy has taken the choice, the
  settings say where to change it.
- A new setting, "Keep the window above other windows", for a window kept open: switched
  off, other windows and dialogs can cover Kudari, and showing it brings it to the front
  again. On Plasma the window is then a normal one that KWin places at the top of the screen.
- On Windows, Kudari is built with Qt 6.12.1, the same version as on Linux.

### Fixed

- A click on the tray icon that took the focus from the open window hides it, instead of
  showing it again at once.
- The text after a character that the PTY cut in two between two reads is no longer lost.
- Screen readers get the names of the buttons and the settings as plain text, not as
  HTML, and every control of the settings on Plasma has a name, also the spin boxes, the
  text fields and the search field of Kirigami Addons 1.16.2.
- The source tarball builds without network again: its configuration of the vendored crates
  was empty.

### Security

- `serde_json` is updated against three advisories.

### Distribution

- The release has a .deb for Ubuntu 26.04 and an .rpm each for Fedora 45 and openSUSE
  Tumbleweed, built from the source tarball and checked with `lintian` and `rpmlint`.

### Documentation

- `ACCESSIBILITY.md` says what works with the keyboard and screen readers, what does not
  yet, and how to report a barrier.
- `BENCHMARK.md` compares Kudari with Konsole, Yakuake, Alacritty, kitty, Ghostty, Contour
  and xterm on one computer.

### Development

- The CI rates the supply chain with OpenSSF Scorecard.
- `tests/windows/bench.ps1` counts context switches and cycles exactly while Kudari waits.

## [0.5.0] - 2026-11-22

Terminals are drawn on the graphics card, output is parsed faster, and on Windows output comes
through many times faster with the console host of Windows Terminal. A panic or costly output
no longer stops all terminals, and links, titles and agents show more of what they are.

### Features

- Terminals are drawn on the graphics card by default: the fills and the glyphs of a frame,
  from an atlas, the badge, translucent terminals and scaled frames. A full screen of colors
  needs 2 to 3 ms in the thread of the window instead of 8 to 9, and 13 to 14 at a scale
  of 2. "Draw terminals:" on the page Appearance of the settings chooses the processor.
- A link of a program whose text says something else shows where it leads in a hint, and
  the menu of the terminal, also on Windows, starts with its address.
- The page Terminal of the settings tells what the history of a terminal takes, and warns
  where all terminals would take more than a quarter of the memory of the computer. The
  dialog for the lines of one terminal tells it as well.
- A new setting limits the frames a second that output alone gets, to 60 or 30, for screens
  faster than that. What is typed still shows at once.
- A new setting lets only the terminal in front copy to the clipboard with OSC 52.
- A new setting gives the graphics of a window hidden for a while back, after 60 s by
  default.
- On Windows, the messages of Kudari from its package are notifications of Windows, in the
  group of their event. Where Windows refuses the global shortcut as Kudari starts, it says
  so, and a key of the number pad can be the shortcut.
- On Windows, the question about an AI agent names where its program lies, and says where
  that is a folder for downloads or temporary files.

### Security

- Links open no desktop entry, by any name or by what is in the file.
- Titles from programs, file names and scripts show no marks of the direction of text, and
  a hint over a link shows hidden characters as a sign.
- A call of an AI agent starts no Kudari, and waits at most 10 s for an answer.

### Fixed

- A panic ends only its terminal, not all of Kudari.
- Costly output, as long repeats or a flood of screen alignments, no longer freezes every
  terminal, and Ctrl+C reaches the program while its output is parsed.
- On Windows, a terminal no longer stops for good when the console host sends more than
  64 KiB at once, as a full screen in colors.
- The copies of the emulator end no terminal for a full stack of keyboard modes of kitty, a
  wide character below the scrolling region or a console that fails to start, and erase,
  copy and keep wide characters as they should.
- A search ends, also for empty matches and wide characters, finds matches where it cannot
  go around them, and highlights them in the text the frame paints.
- Copying takes wide characters that wrapped and lines that start with half of one.
- What an input method composes shows as plain text.
- Terminal images lie on whole pixels of the device.

### Performance

- Output is parsed faster: ASCII without decoding, the parameters of an escape sequence in
  one go, and runs of plain text into the grid a line at a time. Plain text takes 43 % fewer
  instructions in the parser, a full screen of colors 31 % fewer.
- A frame paints, uploads and builds only the lines that changed: a changed line of status
  costs half the processor time, a typed key 28 % less, and up to 77 % less at a scale of 2.
- On Windows, the packages carry the console host of Windows Terminal: plain text comes
  through 19 times as fast, the numbers to 2,000,000 50 times, and ten terminals take
  100 MB less memory. Each terminal takes 1.1 MB less for its pipes, the first one
  starts without waiting for the list of WSL, and settings go to the file a moment after
  they change.
- A hidden window polls every 4 s instead of twice a second, and finds the program in the
  foreground of a terminal once a poll.
- Memory goes back after closing a terminal or clearing its history (126 MB → 60 MB after
  closing a tab with 20,000 lines), and a wider terminal keeps its history at the size of
  its width (3 columns wider took 96 % more memory, now 2 %).
- Searching while typing finds the newest match nearby first; the marks on the scrollbar
  are found once a pixel row. Moving the mouse looks for links only in a new cell.
- Automatic saving of output works only after changes, off the thread of the window; the
  grip of the window and the settings are saved once they settle.

### Development

- `tools/bench.sh` times loads up to an answer of the terminal and has loads of wide
  characters, panels, a status line, typing, scrolling, searching, floods of titles and
  queries and zooming; it measures the graphics card, the same font and history for all
  terminals, other rates of the screen and a second screen.
- `tests/windows/bench.ps1` measures the Windows front end: start, waiting, memory and output
  through ConPTY.
- The copies of `vte` and `alacritty_terminal` are tested against the originals, and the GUI
  test runs with the C++ under AddressSanitizer and UndefinedBehaviorSanitizer.

## [0.4.0] - 2026-11-18

Less work for every frame, above all at a scale of 2 and with a blinking or fading cursor,
and AltGr on Windows types its characters again.

### Fixed

- On Windows, AltGr types its characters in shells of WSL: AltGr and + on a German keyboard
  typed no tilde, as Kudari sent Escape before it as for Alt. With the link numbers on
  Ctrl+Alt, AltGr and 7 to 0 type `{ [ ] }` instead of opening a link.
- A fading cursor fades over its cell with the character in it, rather than into the
  background of the color scheme.

### Performance

- A terminal shows its image as a texture of its own: no frame is converted, copied or
  cleared on its way to the screen any more. Taking in output costs 7 to 12 % less CPU time
  at a scale of 1 and 21 to 43 % less at a scale of 2, where a full screen of colors now
  draws 58 frames a second instead of 47. Each window keeps 14 MB less memory.
- The cursor has an image of its own: blinking and fading only change how much of it
  shows. A blinking cursor costs 1.2 ms of CPU a second instead of 7.1 in 0.3.0, a fading
  one 12 ms instead of 99.
- A terminal refreshes once a frame rather than for every piece of output: with seq, 48
  times a second instead of 3666. A full screen of colors comes in 6 % faster.

### Development

- `tools/bench.sh --scenarios` measures the start, showing the window, a second start,
  waiting and memory; `--perf` profiles the loads; several builds compare in the same runs
  with a verdict.
- A build with the feature `stats` counts what Kudari does, for the bench and the GUI test,
  which now checks that nothing is painted while nothing happens and waits until Kudari has
  settled instead of fixed pauses.
- `cargo bench -p kudari-core` counts instructions, and `tools/bench-compare.py` compares
  them between two states.

## [0.3.0] - 2026-11-17

Faster and leaner drawing, a cursor that rests, a safer Windows build, and 137 fixes
from a review of the whole code.

### Security

- On Windows, Kudari loads libraries only from its own folder, from System32 and from the
  folder of Qt. Before, a `conpty.dll` in the folder Kudari was started from, or in any
  folder of PATH, ran inside Kudari with every new terminal.
- Output can no longer end Kudari with all its terminals: a view that output scrolled past
  the history, and the cursor of the selection mode left outside the grid after a switch
  to the alternate screen, are put back before they are read, and a pane keeps at least
  two columns.
- Output can no longer take all memory: an OSC sequence without an end stops at 8 MiB for
  a text to copy and at 64 KiB for anything else, combining marks on a cell are capped,
  and the answers that wait for the window are bounded. A copy beyond the limit copies
  nothing rather than its start.
- Titles that programs set show as text, never as markup.
- A call over D-Bus never runs after its caller heard that it timed out.

### Features

- A blinking cursor rests, steady and shown, after 15 seconds without input or output; the
  new setting "Stop blinking after" changes the time. It blinks in the cycle of the system,
  stays steady where the system turned blinking off, and starts anew with every key.
- The kitty keyboard protocol sends the code of the base key for a shifted key and the text
  of a key, and reports only the flags that Kudari carries out.

### Performance

- Terminals in tabs in the background are drawn only when they show, and give back their
  image and texture meanwhile: some 14 MB of memory and more on the graphics card for each
  tab at 2560×1440. A hidden window draws nothing either.
- A cursor that blinks or fades draws nothing while a program hides it or the view is
  scrolled away from it, nor once it rests; a fading cursor used to cost a tenth of a core.
- Frames take less work: glyphs are drawn in runs for each font and color, into an image
  that Qt neither clears nor blends; cells of one background are one rectangle; no string
  is made for each cell; and a key draws one frame, with its echo, instead of two. At a
  scale of 2, the frames that came late during heavy output fell from about half to almost
  none.
- On Windows, the terminals share one look at the processes: an idle Kudari with ten tabs
  went from about a tenth to a fiftieth of a core.

### Bug fixes

- 137 fixes from a review of the whole code, among them: the app logic and the window,
  the search and the scrollbar, links and their numbers, mouse, keyboard and the selection,
  copying as HTML, settings and titles, tabs and monitors, D-Bus and agents, the import
  from Yakuake and Konsole, the dialogs and translations, and the Windows front end.
- Lines of tables are as wide in every cell at a fractional scale such as 125 %.
- A tab in the background keeps its size and wraps nothing on a switch of tabs.
- Calls over D-Bus that arrive before the window is ready are kept, and the window shows
  again with the next shortcut after its screen went away.

### For developers

- `tools/bench.sh` names the build and the computer it measured, cleans the environment,
  and reports the median and spread of its runs with a warm-up run and a shuffled order;
  for Kudari, the times of its frames, the CPU time of each thread, how often it wakes up,
  its memory, and a terminal that waits (`--loads idle`, `--set`, `--detail`).
- Release builds compile the C++ parts with `QT_NO_DEBUG`, through a fix in cxx-qt that is
  part of its next release.
- Rust 1.100 and updated dependencies; Kudari builds with KDE Frameworks 6.32.

## [0.2.0] - 2026-11-13

The first release: a drop-down terminal for KDE Plasma on Wayland and for Windows 11, in
Rust, cxx-qt and QML, which keeps the workflow of Yakuake.

### Features

- A window that slides down from the top edge on a global shortcut, F12 by default, with
  width, height, screen and position to choose, and a grip to change the height.
- Sessions as tabs in a single bar with Plasma's own controls, each divided into several
  terminals side by side or stacked, with splitters to drag and tabs to move.
- Terminals on `alacritty_terminal`: colors, fonts and icons follow the Plasma theme;
  search, selection mode, scrollback markers, links to URLs and files, a badge, margins
  and a vertical line; Konsole's `.keytab` key bindings.
- Monitors for activity, silence and finished processes, also as one-shot monitors, and
  locks against closing a session or typing into it.
- Yakuake's D-Bus interface under the name `io.github.marcjose.kudari`, so scripts carry
  over; running commands over D-Bus is off unless switched on.
- A first-start dialog for the shortcut, which takes over the settings of Yakuake and of
  Konsole's default profile on request, reading their files only.
- `kudari mcp`, a Model Context Protocol server through which AI agents read the
  terminals and, if allowed, type commands that wait for the user's Return. It is off by
  default, and Kudari asks the user before each new agent gets access.
- A German and a British English translation, a man page, and notifications through
  KNotification.
- A version for Windows 11 with the same settings in the style of Windows, its accent color
  and light or dark mode: Ctrl+F12 by default, tabs and split terminals for the Command
  Prompt, PowerShell and WSL, as an MSIX package, a ZIP archive and manifests for winget,
  signed with a certificate of its own. Its menus name their shortcuts, and its bar has the
  order of the KDE version.
- Packages for Arch Linux in `packaging/aur`: `kudari-bin` from the release and `kudari-git`
  from `main`.
- Releases with checksums signed through Sigstore, build provenance, SBOMs, and a Linux
  package that is rebuilt and compared byte for byte before it is published.
