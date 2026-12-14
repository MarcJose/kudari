# Benchmark

How fast Kudari takes in output, how much processor time and memory it takes, how quickly
it answers a key and how still it stays while it waits, next to other terminals on the
same computer. `tools/bench.sh` makes all the numbers below; the last section says how to
repeat them. Compare numbers only from the same computer: the processor, the graphics card
and the versions of Qt, KWin and Mesa all change them.

## Setup

Measured on 2026-12-12 with Kudari 0.6.0, a release build of the tag.

| | |
|---|---|
| Computer | AMD Ryzen 7 9800X3D, 16 threads, governor `performance`; AMD Radeon RX 6600 |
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
below 2 % for nearly all, and below 3 % for every one.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain`: 24 MB of text | 0.16 | 0.16 | 0.19 | 0.16 | **0.14** | 0.54 | 0.74 | 0.74 | 0.16 |
| `color`: 28 MB in 256 colors | **0.13** | 0.14 | 0.22 | 0.31 | 0.50 | 0.44 | 0.49 | 0.48 | 0.14 |
| `unicode`: 20 MB of wide characters, emoji and combining marks | **0.10** | **0.10** | 0.19 | 0.28 | 0.36 | 0.36 | 0.52 | 0.51 | 0.15 |
| `frames`: 300 full screens, every cell in colors of its own | **0.42** | 0.49 | 0.58 | 1.04 | 0.68 | 14.33 | 1.60 | 1.54 | 0.88 |
| `boxes`: 300 screens of panels with lines, blocks and braille | 0.05 | 0.05 | 0.06 | **0.03** | 0.22 | 1.95 | 0.18 | 0.18 | 0.05 |
| `seq`: the numbers up to 2,000,000 | **0.46** | **0.46** | 0.55 | 0.54 | 0.52 | 1.52 | 1.91 | 1.91 | 0.53 |

Kudari parses through Alacritty's terminal library, as Alacritty does, and draws on a
thread of its own, so the two stay close. Against Konsole and Yakuake, which share their
terminal part, Kudari takes in output 3.7 to 5.0 times as fast. kwi parses on its main thread
and keeps up with Kudari for plain text and colors, but takes half as long again for wide
characters and twice as long for full screens.

## Processor time under load

Milliseconds of processor time, all threads together, for each megabyte of a load; less is
better.

| Load | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| `plain` | 7.0 | 6.8 | 10.0 | 9.8 | 8.3 | 22.8 | 31.0 | 31.1 | 7.7 |
| `color` | 4.8 | 5.0 | 8.0 | 17.5 | 19.0 | 15.4 | 17.3 | 17.3 | 5.5 |
| `unicode` | 8.4 | 5.6 | 10.3 | 25.2 | 19.9 | 18.2 | 26.5 | 25.8 | 9.2 |
| `frames` | 3.7 | 3.7 | 4.3 | 12.5 | 8.9 | 30.3 | 12.2 | 12.0 | 9.3 |
| `boxes` | 4.2 | 3.2 | 3.4 | 3.7 | 21.7 | 36.6 | 11.6 | 11.5 | 3.7 |
| `seq` | 28.8 | 28.4 | 60.4 | 46.0 | 43.2 | 101.7 | 128.3 | 127.9 | 37.2 |

During the loads `plain`, `color`, `frames`, `boxes` and `seq`, Qt Quick drew 58 to 60 frames a
second for Kudari, at 60 Hz. Wide characters and emoji are the exception: there it drew 33
frames a second. One frame in each run took up to 66 ms to paint: the first one with these
characters since Kudari started, in which Qt asks `fontconfig` once for each new character
which font has it. Kudari keeps what it laid out, and the frames after it took 1 to 2 ms.
The load lasts only a tenth of a second, so that one frame weighs heavily.

## Keys

100 keys, 50 ms apart, each echoed by the shell. Milliseconds from the press of a key in KWin
until the terminal writes it to the shell, over all runs.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| median | 0.23 | 0.12 | 0.13 | 0.21 | 0.05 | 0.15 | 0.24 | 0.23 | 0.16 |
| 95 % of the keys within | 0.28 | 0.15 | 0.17 | 0.45 | 0.11 | 0.17 | 0.26 | 0.26 | 0.41 |
| processor time per key | 1.07 | 0.55 | 0.37 | 0.93 | 0.84 | 0.08 | 0.68 | 0.68 | 1.03 |

Kudari shows the echo in the next frame: 1.0 ms after the key in the median, and 95 % of the
keys within 1.5 ms, with one frame for each key. Every terminal takes about twice as long as in the previous
version of this document, which points to the newer system, as under Waiting.

## Waiting

Ten seconds without output, with the window shown.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| processor time, ms | 4 | 1 | 7 | 15 | 1 | 0 | 0 | 0 | 1 |
| wake-ups a second | 4 | 0 | 14 | 35 | 2 | 0 | 0 | 0 | 2 |

Kudari alone, in milliseconds of processor time a second:

| Situation | Processor time | Wake-ups a second | Frames a second |
|---|---|---|---|
| started, the window never shown | 0.08 | 0 | 0 |
| shown, nothing happens | 0.28 | 2 | 0 |
| hidden after it was shown | 0.03 | 0 | 0 |
| shown, with a blinking cursor | 2.16 | 53 | 2 |
| the blinking cursor after 15 s, at rest | 0.29 | 2 | 0 |
| shown, with a fading cursor | 20.65 | 795 | 30 |
| ten lines a second in a tab in the background | 0.96 | 14 | 0 |
| the same, with the window hidden | 0.31 | 11 | 0 |

The cursor does not blink by default, and the fading cursor is an option of its own. These
numbers are two to four times those of Kudari 0.5.0 in the previous version of this
document. Kudari 0.5.0, measured again on this system, takes as much: the difference comes
from the newer Linux, KWin and Qt, not from Kudari.

## Memory

Private memory in MB after the loads, and the memory on the graphics card. Kudari keeps an
image of each terminal on the graphics card.

| | Kudari | Alacritty | kitty | Ghostty | Contour | xterm | Konsole | Yakuake | kwi |
|---|---|---|---|---|---|---|---|---|---|
| after typing, with a short history | 69 | 39 | 49 | 81 | 122 | 6 | 50 | 50 | 77 |
| after all six loads, with a full history | 169 | 105 | 148 | 140 | 163 | 94 | 59 | 58 | 133 |
| on the graphics card | 122 | 48 | 54 | 160 | 210 | – | – | – | 137 |

Kudari alone, in MB:

| Situation | Private | Resident | Proportional | Graphics card |
|---|---|---|---|---|
| 1 tab | 58 | 210 | 88 | 115 |
| 5 tabs | 67 | 218 | 96 | 134 |
| 10 tabs | 81 | 233 | 111 | 130 |
| 1 tab, hidden past the time to free its graphics memory | 42 | 193 | 71 | 130 |
| 1 tab with 20,000 lines of history | 123 | 275 | 153 | 132 |

A line of history takes 12 bytes for each column, 3.2 MB for each 1,000 lines of 280
columns. Most of the resident memory belongs to Qt, KDE Frameworks and Mesa, which other
programs of the desktop share; the proportional memory divides the shared part among the
programs that use it.

## Start

Milliseconds from the start of the process, the median of 5 runs.

| Step | ms |
|---|---|
| the name on D-Bus, where a second start finds it | 31 |
| ready, with the QML loaded | 109 |
| the first frame | 115 |
| showing the window the first time, from the shortcut to the frame | 9 |
| showing it again | 5 |
| a second start, which only shows or hides the running Kudari | 36 |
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
