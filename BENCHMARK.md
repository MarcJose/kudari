# Benchmark

How fast Kudari takes in output, how much processor time and memory it takes, how quickly
it answers a key and how still it stays while it waits, next to other terminals on the
same computer. `tools/bench.sh` makes all the numbers below; the last section says how to
repeat them. Compare numbers only from the same computer: the processor, the graphics card
and the versions of Qt, KWin and Mesa all change them.

## Setup

Measured on 2026-12-14 with Kudari 0.7.0, a release build of the code of the release.

| | |
|---|---|
| Computer | AMD Ryzen 7 9800X3D, 16 threads, governor `performance`, power profile `performance`; AMD Radeon RX 6600 |
| System | Arch Linux, Linux 7.3.8, KWin 6.8.4, Qt 6.12.1, Mesa 26.3.1 |
| Screen | a virtual KWin of 2560×1440 pixels at 60 Hz, scale 1; xterm through Xwayland |
| Terminals | Konsole and Yakuake 26.12.0, Alacritty 0.17.0, kitty 0.51.1, Ghostty 1.4.0, Contour 0.7.0, xterm, kwi 0.2.0 |
| Font and history | Hack at 11 points and 10,000 lines of history for all, except Contour, which takes neither, and Ghostty, which counts its history in bytes |
| Runs | 5 for each terminal and load, after a warm-up run that does not count, in an order shuffled for each run |

Each terminal runs full screen in the virtual KWin, on a D-Bus of its own and with settings
of its own. A load counts from its first byte until the terminal answers a query of the
cursor after its last one, when it has read and parsed all of it. Drawing goes on at the
rate of the screen meanwhile. With the same font, the terminals still have different
numbers of cells, from 280×76 to 284×84 (Contour 256×62), as the height of a line, the margins
and the rounding differ.

## Throughput

Seconds for each load, the median of the runs; less is better. The spread of the runs was
below 2 % for nearly all, and below 4 % for every one but Ghostty with `boxes`, which lasts
only 30 ms.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain`: 24 MB of text | 0.16 | 0.16 | 0.19 | 0.16 | **0.14** | 0.54 | 0.74 | 0.73 | 0.15 |
| `color`: 28 MB in 256 colors | **0.13** | **0.13** | 0.22 | 0.32 | 0.50 | 0.43 | 0.48 | 0.48 | 0.14 |
| `unicode`: 20 MB of wide characters, emoji and combining marks | 0.11 | **0.10** | 0.19 | 0.28 | 0.34 | 0.35 | 0.52 | 0.51 | 0.16 |
| `frames`: 300 full screens, every cell in colors of its own | **0.43** | 0.47 | 0.59 | 1.05 | 0.65 | 14.59 | 1.60 | 1.56 | 0.88 |
| `boxes`: 300 screens of panels with lines, blocks and braille | 0.05 | 0.05 | 0.06 | **0.03** | 0.22 | 1.97 | 0.18 | 0.18 | 0.05 |
| `seq`: the numbers up to 2,000,000 | **0.45** | 0.46 | 0.55 | 0.53 | 0.52 | 1.52 | 1.90 | 1.90 | 0.51 |

Kudari parses through Alacritty's terminal library, as Alacritty does, and draws on a
thread of its own, so the two stay close. Against Konsole and Yakuake, which share their
terminal part, Kudari takes in output 3.7 to 4.8 times as fast. kwi parses on its main thread
and keeps up with Kudari for plain text and colors, but takes half as long again for wide
characters and twice as long for full screens.

## Processor time under load

Milliseconds of processor time, all threads together, for each megabyte of a load; less is
better.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain` | 6.9 | 7.0 | 10.4 | 10.7 | 8.2 | 22.5 | 31.0 | 30.9 | 7.5 |
| `color` | 4.9 | 4.9 | 8.5 | 19.3 | 19.0 | 15.1 | 17.3 | 17.1 | 5.6 |
| `unicode` | 9.2 | 5.7 | 10.7 | 26.6 | 19.2 | 17.8 | 26.7 | 25.8 | 9.4 |
| `frames` | 3.8 | 3.6 | 4.4 | 12.8 | 8.6 | 29.5 | 12.2 | 12.1 | 9.3 |
| `boxes` | 4.0 | 3.2 | 3.4 | 3.8 | 21.5 | 35.0 | 11.5 | 11.5 | 3.8 |
| `seq` | 28.8 | 28.5 | 62.9 | 47.9 | 43.7 | 101.5 | 127.5 | 127.5 | 35.7 |

During the loads `plain`, `color`, `frames`, `boxes` and `seq`, Qt Quick drew 56 to 60 frames a
second for Kudari, at 60 Hz. Wide characters and emoji are the exception: there it drew 39
frames a second. One frame in each run took up to 67 ms to paint: the first one with these
characters since Kudari started, in which Qt asks `fontconfig` once for each new character
which font has it. Kudari keeps what it laid out, and the frames after it took 1 to 2 ms.
The load lasts only a tenth of a second, so that one frame weighs heavily.

## Keys

100 keys, 50 ms apart, each echoed by the shell. Milliseconds from the press of a key in KWin
until the terminal writes it to the shell, over all runs.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| median | 0.08 | 0.05 | 0.05 | 0.33 | 0.05 | 0.05 | 0.09 | 0.09 | 0.12 |
| 95 % of the keys within | 0.11 | 0.07 | 0.07 | 0.50 | 0.07 | 0.07 | 0.11 | 0.11 | 0.15 |
| processor time per key | 0.71 | 0.36 | 0.34 | 1.05 | 0.70 | 0.03 | 0.29 | 0.28 | 0.83 |

Kudari shows the echo in the next frame: 0.5 ms after the key in the median, and 95 % of the
keys within 1.0 ms, with one frame for each key. Most terminals take a third to half as long
as in the previous version of this document, and less processor time; Contour stays the
same, and Ghostty takes longer. The main difference in the setup is the power profile,
`balanced` then and `performance` now, as under Waiting.

## Waiting

Ten seconds without output, with the window shown.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| processor time, ms | 2 | 0 | 9 | 29 | 2 | 0 | 0 | 0 | 1 |
| wake-ups a second | 4 | 0 | 14 | 36 | 2 | 0 | 0 | 0 | 1 |

Kudari alone, in milliseconds of processor time a second:

| Situation | Processor time | Wake-ups a second | Frames a second |
|---|---|---|---|
| started, the window never shown | 0.03 | 0 | 0 |
| shown, nothing happens | 0.08 | 2 | 0 |
| hidden after it was shown | 0.01 | 0 | 0 |
| shown, with a blinking cursor | 2.61 | 53 | 2 |
| the blinking cursor after 15 s, at rest | 0.08 | 2 | 0 |
| shown, with a fading cursor | 12.85 | 786 | 30 |
| ten lines a second in a tab in the background | 0.25 | 14 | 0 |
| the same, with the window hidden | 0.10 | 11 | 0 |

The cursor does not blink by default, and the fading cursor is an option of its own. Without
frames, these numbers are a quarter to a third of those in the previous version of this
document, which measured with the power profile `balanced`; the fading cursor takes 40 % less,
and the blinking cursor a fifth more.

## Memory

Private memory in MB after the loads, and the memory on the graphics card. Kudari keeps an
image of each terminal on the graphics card.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| after typing, with a short history | 65 | 39 | 50 | 79 | 120 | 6 | 53 | 52 | 80 |
| after all six loads, with a full history | 163 | 111 | 152 | 140 | 166 | 89 | 65 | 64 | 140 |
| on the graphics card | 131 | 48 | 54 | 160 | 210 | – | – | – | 139 |

Kudari alone, in MB:

| Situation | Private | Resident | Proportional | Graphics card |
|---|---|---|---|---|
| 1 tab | 59 | 199 | 87 | 113 |
| 5 tabs | 62 | 202 | 90 | 131 |
| 10 tabs | 72 | 212 | 100 | 131 |
| 1 tab, hidden past the time to free its graphics memory | 44 | 184 | 72 | 129 |
| 1 tab with 20,000 lines of history | 124 | 264 | 152 | 129 |

A line of history takes 12 bytes for each column, 3.3 MB for each 1,000 lines of 280
columns. Most of the resident memory belongs to Qt, KDE Frameworks and Mesa, which other
programs of the desktop share; the proportional memory divides the shared part among the
programs that use it.

## Start

Milliseconds from the start of the process, the median of 5 runs.

| Step | ms |
|---|---|
| the name on D-Bus, where a second start finds it | 30 |
| ready, with the QML loaded | 110 |
| the first frame | 116 |
| showing the window the first time, from the shortcut to the frame | 9 |
| showing it again | 4 |
| a second start, which only shows or hides the running Kudari | 31 |
| `kudari --version` | 26 |

## On Windows

`tests/windows/bench.ps1` measures the start, the waiting and the loads of Kudari on Windows,
but not yet next to other terminals. There, the console host of Windows stands between the
shell and every terminal and sets the pace of the output; CONTRIBUTING.md tells how to run
it.

## Repeating the measurement

Build a release of Kudari, then measure it next to every other terminal installed, with the
same font and history. Without `--binary`, `tools/bench.sh` measures an installed Kudari
before the build, so give it as below if one is installed. The loads `typing`, `burst`,
`scroll`, `search` and `resize` need `wayland-scanner` and a C compiler, as the comment at
the top of `tools/bench.sh` says:

```sh
cargo build --release
tools/bench.sh --binary target/release/kudari --font 'Hack:11' --history 10000
tools/bench.sh --binary target/release/kudari --font 'Hack:11' --history 10000 --loads typing,idle
tools/bench.sh --binary target/release/kudari --font 'Hack:11' --history 10000 --scenarios
```

The first takes the loads, the second the keys and the waiting, the third Kudari alone. The
report of each starts with the versions and the computer it measured, and warns of a busy
computer or a processor that is not set for performance. `tools/bench.sh` itself describes
its options at its top. This document gets new numbers with the releases that change them.
