# Benchmark

How fast Kudari takes in output, how much processor time and memory it takes, how quickly
it answers a key and how still it stays while it waits, next to other terminals on the
same computer. `tools/bench.sh` makes all the numbers below; the last section says how to
repeat them. Compare numbers only from the same computer: the processor, the graphics card
and the versions of Qt, KWin and Mesa all change them.

## Setup

Measured on 2026-12-24 with Kudari 0.11.0, a release build of the code of the release.

| | |
|---|---|
| Computer | AMD Ryzen 7 9800X3D, 16 threads, governor `performance`, power profile `performance`; AMD Radeon RX 6600 |
| System | Arch Linux, Linux 7.3.10, KWin 6.8.4, Qt 6.12.1, Mesa 26.3.3 |
| Screen | a virtual KWin of 2560×1440 pixels at 60 Hz, scale 1; xterm through Xwayland |
| Terminals | Konsole and Yakuake 26.12.0, Alacritty 0.17.0, kitty 0.51.1, Ghostty 1.4.0, Contour 0.8.0, xterm, kwi 0.2.0 |
| Font and history | Hack at 11 points and 10,000 lines of history for all, except Contour, which takes neither, and Ghostty, which counts its history in bytes |
| Runs | 5 for each terminal and load, after a warm-up run that does not count, in an order shuffled for each run |

Each terminal runs full screen in the virtual KWin, on a D-Bus of its own and with settings
of its own. A load counts from its first byte until the terminal answers a query of the
cursor after its last one, when it has read and parsed all of it. Drawing goes on at the
rate of the screen meanwhile. With the same font, the terminals still have different
numbers of cells, from 280×76 to 284×84 (Contour 253×62), as the height of a line, the margins
and the rounding differ.

## Throughput

Seconds for each load, the median of the runs; less is better. The spread of the runs was
below 3 % for nearly all, and at most 4 % for every one.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain`: 24 MB of text | 0.16 | 0.16 | 0.19 | 0.16 | **0.15** | 0.53 | 0.73 | 0.73 | **0.15** |
| `color`: 28 MB in 256 colors | **0.13** | **0.13** | 0.22 | 0.31 | 0.22 | 0.43 | 0.48 | 0.48 | 0.15 |
| `unicode`: 20 MB of wide characters, emoji and combining marks | **0.10** | **0.10** | 0.19 | 0.28 | 0.32 | 0.34 | 0.51 | 0.51 | 0.15 |
| `frames`: 300 full screens, every cell in colors of its own | **0.43** | 0.46 | 0.57 | 1.06 | 0.64 | 14.68 | 1.57 | 1.51 | 0.88 |
| `boxes`: 300 screens of panels with lines, blocks and braille | 0.05 | 0.05 | 0.06 | **0.03** | 0.17 | 1.96 | 0.18 | 0.18 | 0.05 |
| `seq`: the numbers up to 2,000,000 | 0.47 | **0.46** | 0.55 | 0.54 | 0.52 | 1.50 | 1.90 | 1.90 | 0.52 |

Kudari parses through Alacritty's terminal library, as Alacritty does, and draws on a
thread of its own, so the two stay close. Against Konsole and Yakuake, which share their
terminal part, Kudari takes in output 3.8 to 4.9 times as fast. kwi parses on its main thread
and keeps up with Kudari for plain text and colors, but takes half as long again for wide
characters and twice as long for full screens.

## Processor time under load

Milliseconds of processor time, all threads together, for each megabyte of a load; less is
better.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain` | 6.9 | 7.1 | 10.1 | 10.7 | 9.8 | 22.2 | 30.8 | 30.8 | 7.7 |
| `color` | 4.8 | 4.9 | 8.2 | 18.8 | 8.5 | 15.2 | 17.3 | 17.2 | 5.7 |
| `unicode` | 8.7 | 5.6 | 10.5 | 26.4 | 18.0 | 17.4 | 26.2 | 25.9 | 9.3 |
| `frames` | 3.8 | 3.5 | 4.3 | 12.8 | 8.5 | 28.7 | 12.0 | 11.7 | 9.3 |
| `boxes` | 3.8 | 3.2 | 3.3 | 3.8 | 17.1 | 35.0 | 11.6 | 11.6 | 3.9 |
| `seq` | 28.4 | 27.4 | 63.5 | 49.7 | 54.3 | 100.7 | 127.5 | 127.2 | 36.6 |

During the loads `plain`, `color`, `frames`, `boxes` and `seq`, Qt Quick drew 50 to 60 frames a
second for Kudari, at 60 Hz. Wide characters and emoji are the exception: there it drew 32
frames a second. One frame in each run took up to 65 ms to paint: the first one with these
characters since Kudari started, in which Qt asks `fontconfig` once for each new character
which font has it. Kudari keeps what it laid out, and most of the frames after it took less
than 1 ms. The load lasts only a tenth of a second, so that one frame weighs heavily.

## Keys

100 keys, 50 ms apart, each echoed by the shell. Milliseconds from the press of a key in KWin
until the terminal writes it to the shell, over all runs.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| median | 0.24 | 0.12 | 0.15 | 0.24 | 0.08 | 0.15 | 0.24 | 0.23 | 0.37 |
| 95 % of the keys within | 0.29 | 0.16 | 0.17 | 0.49 | 0.17 | 0.17 | 0.27 | 0.27 | 0.44 |
| processor time per key | 1.07 | 0.67 | 0.47 | 1.24 | 1.24 | 0.09 | 0.73 | 0.73 | 1.36 |

Kudari shows the echo in the next frame: 0.9 ms after the key in the median, and 95 % of the
keys within 1.4 ms, with one frame for each key.

Most terminals take two to three times as long as in the previous version of this document,
also those whose version is the same. So does Kudari 0.7.0, measured again on the same day
next to 0.11.0: 0.24 ms for a key and 1.07 ms of processor time, the same as 0.11.0. The
difference comes from the system, not from Kudari.

## Waiting

Ten seconds without output, with the window shown.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| processor time, ms | 4 | 1 | 7 | 16 | 1 | 0 | 0 | 0 | 1 |
| wake-ups a second | 4 | 0 | 12 | 35 | 2 | 0 | 0 | 0 | 2 |

Kudari alone, in milliseconds of processor time a second:

| Situation | Processor time | Wake-ups a second | Frames a second | Processor time of 0.7.0 |
|---|---|---|---|---|
| started, the window never shown | 0.08 | 0 | 0 | 0.08 |
| shown, nothing happens | 0.29 | 2 | 0 | 0.26 |
| hidden after it was shown | 0.03 | 0 | 0 | 0.03 |
| shown, with a blinking cursor | 1.80 | 54 | 2 | 2.04 |
| the blinking cursor after 15 s, at rest | 0.26 | 2 | 0 | 0.30 |
| shown, with a fading cursor | 22.98 | 795 | 30 | 23.59 |
| ten lines a second in a tab in the background | 0.75 | 14 | 0 | 0.77 |
| the same, with the window hidden | 0.32 | 10 | 0 | 0.32 |

The cursor does not blink by default, and the fading cursor is an option of its own. Most of
these numbers are around three times those in the previous version of this document. The last
column shows Kudari 0.7.0, measured again on the same day with 3 runs: it takes as much as
0.11.0, so this difference comes from the system as well.

## Memory

Private memory in MB after the loads, and the memory on the graphics card. Kudari keeps an
image of each terminal on the graphics card.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| after typing, with a short history | 58 | 39 | 50 | 78 | 94 | 6 | 46 | 45 | 77 |
| after all six loads, with a full history | 149 | 104 | 146 | 134 | 141 | 89 | 53 | 52 | 130 |
| on the graphics card | 126 | 48 | 54 | 160 | 218 | – | – | – | 136 |

Kudari alone, in MB:

| Situation | Private | Resident | Proportional | Graphics card |
|---|---|---|---|---|
| 1 tab | 51 | 217 | 69 | 112 |
| 5 tabs | 57 | 224 | 75 | 128 |
| 10 tabs | 68 | 234 | 85 | 128 |
| 1 tab, hidden past the time to free its graphics memory | 40 | 207 | 58 | 127 |
| 1 tab with 20,000 lines of history | 116 | 282 | 134 | 127 |

A line of history takes 12 bytes for each column, 3.2 MB for each 1,000 lines of 281
columns. Most of the resident memory belongs to Qt, KDE Frameworks and Mesa, which other
programs of the desktop share; the proportional memory divides the shared part among the
programs that use it.

Nearly all the terminals take less private memory than in the previous version of this
document, so most of that comes from the system too: measured again on the same day, Kudari
0.7.0 takes 55 MB with 1 tab, 4 MB more than 0.11.0.

## Start

Milliseconds from the start of the process, the median of 5 runs.

| Step | ms |
|---|---|
| the name on D-Bus, where a second start finds it | 31 |
| ready, with the QML loaded | 110 |
| the first frame | 115 |
| showing the window the first time, from the shortcut to the frame | 9 |
| showing it again | 5 |
| a second start, which only shows or hides the running Kudari | 36 |
| `kudari --version` | 18 |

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
