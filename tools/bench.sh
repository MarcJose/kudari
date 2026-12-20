#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Measures how fast terminals take in output and, for Kudari, how long Qt Quick needs for
# each frame meanwhile, to compare terminals and a change to the drawing before and after:
#
#   tools/bench.sh [--binary [NAME=]PATH] [--rev [NAME=]REV] [--runs N] [--warmup N] [--seed N]
#                  [--loads LOAD,...]
#                  [--set GROUP.KEY=VALUE] [--scale N] [--font FAMILY:SIZE] [--history N]
#                  [--refresh HZ] [--outputs 1|2] [--detail] [--scenarios] [--perf]
#                  [--qml-profile] [--keep] [--keep-env] [TERMINAL...]
#
# The terminals are kudari, yakuake, konsole, alacritty, kitty, ghostty, contour, xterm and
# kwi; without any, every one of them that is installed. Kudari is the installed one, or else
# the release build (cargo build --release); --binary names another. Several builds of Kudari
# compare in the same runs: each --binary NAME=PATH, and each --rev [NAME=]REV, which builds
# that commit with cargo build --release in a worktree under ~/.cache and keeps the build for
# the next time, runs as a terminal of its own, kudari@NAME. The report then compares each
# with the first, load by load, and says whether it is faster, slower or no different. NAME
# is lower case letters, digits and _. Each run measures every
# terminal once, in an order shuffled for each run; --seed repeats an order. Five runs count
# by default, after one warm-up run that does not (--warmup). The report shows for each load
# the median of the runs, its spread, a 95 % interval of the median, the fastest and the
# slowest run and the runs far from the others; the CPU time of each terminal during the
# load and its busiest threads, and the memory after each load; for a terminal that draws on
# the graphics card itself, the time the card worked for it, and where the card has a sensor,
# its power and the joules it took above idle during each load, against a second before it;
# for Kudari, how often and how fast Qt Quick drew meanwhile, and with --detail the times of
# its frames in detail. The energy of the processor (RAPL) needs root and is not read; to see
# it, run perf stat -a -e power/energy-pkg/ yourself around a load of your own. A
# build with the feature stats (cargo build --release --features stats) adds what Kudari
# counted during each load: wakeups, refreshes and paints a second, the waits for the lock of
# a terminal and in the queue of the Qt thread, and the parts of a frame.
# --loads picks some of plain, color, unicode, frames, boxes and seq; or partial, a line of
# status that changes every 16 ms for ten seconds, for the cost of a small change; or idle:
# ten seconds without output, for the CPU time and the wakeups of a terminal that waits. Four
# loads give input through the fake input of KWin and need wayland-scanner and a C compiler:
# typing, 100 keys 50 ms apart, and burst, 100 keys at once, each echoed at once, for the time
# from a key to the terminal and in Kudari to the frame that shows it; scroll, 100 turns of the
# wheel up through a history of 20,000 lines and 100 down, 16 ms apart; and search, the plain
# text with all matches of a search highlighted, in Kudari alone. Five loads flood a terminal
# with what it has to act on beside its text: titles, 300,000 changes of the title; osc,
# 100,000 lines with a working directory, links, marks of the prompt and copies to the
# clipboard; bells, 300,000 of them; queries, 100,000 queries of the device attributes in
# batches of 1,000, each answered before the next, whose answers the report counts; and
# combining, cells with four combining marks each. query asks 200 times each for the place
# of the cursor, the device attributes and the color of the background, alone and while the
# frames load goes to the terminal, and the report gives the round trips. resize makes the
# font 10 steps larger and 10 smaller with Ctrl and = or -, 0.5 s apart, with a history of
# 20,000 lines to wrap anew, through the same fake input: for Kudari, the time from each shortcut to its frame; set
# Terminal.HistoryLines for a longer history. --set gives Kudari a setting
# for the measurement, such as --set Terminal.BlinkingCursor=true, once for each. --scale
# scales the screen as for a HiDPI display, and --keep keeps the data and the logs of the
# terminals. --scenarios measures Kudari alone instead of the loads: its start and its
# phases, showing the window, a second start and --version, CPU time, wakeups and frames
# while it waits in nine situations, its memory with 1, 5 and 10 tabs, hidden and after
# closing them, on the graphics card too, and what a full history adds; see
# tools/bench-scenarios.sh. --perf samples Kudari with perf during the loads and keeps the
# data; the report gives the command of perf report for each load. A build of the profile
# profiling names the functions; CONTRIBUTING.md tells how to build one. --qml-profile records
# what QML does with qmlprofiler, over a local socket, and the report sums up its bindings and
# signal handlers; it needs a build with the feature qml-profile.
#
# The report starts with what was measured on what: the build of Kudari with its hash and
# origin, the processor and its clock, the versions of Qt, KWin and Mesa. It warns about a
# busy computer, a clock that is not set for performance, and a release build that is newer
# than the Kudari measured. Variables of Qt, Mesa, KWin and the dynamic loader (QT_*, QSG_*,
# QML_*, MESA_*, LIBGL_*, __GL_*, KWIN_*, LD_*) would change the measurement silently; they
# are removed, and --keep-env keeps them.
#
# All of them run full screen in a virtual KWin of 2560x1440, xterm through Xwayland, on a
# D-Bus and with settings of their own, so the desktop and its settings stay out of it. The
# loads are plain text, text in 256 colors, wide characters, emoji and combining marks, 300
# full screens with colors of their own in every cell, as a busy program draws them, 300 of
# panels framed in lines with bars of blocks and graphs of braille, as system monitors draw
# them, and the numbers up to 2,000,000. Kudari draws lines and blocks itself, and braille
# with the font unless --set Terminal.FontBrailleCharacters=false. A load is timed
# on the monotonic clock from its first byte to the answer of the terminal to a query of the
# cursor (DSR) after its last, when the terminal has read and parsed all of it; the report
# gives that query alone and how long each terminal still worked after the last byte. Each
# terminal keeps its own font, so the number of cells differs between them, unless --font
# 'FAMILY:SIZE' gives all the same one; --history N gives them all N lines of history as well.
# Both go to Kudari and kwi as settings, to Konsole and Yakuake in a profile, and to
# alacritty, kitty and xterm on their command line; ghostty takes the font, and its history
# counts bytes, not lines; contour takes neither. The report warns when the cells still
# differ by more than 5 %, as the height of a line, the margins and the rounding of the
# width of a cell differ between terminals. The virtual screen shows 60 frames a second;
# --refresh HZ gives it that rate instead, as a mode of its own that kscreen-doctor adds,
# and the measurement stops if it does not take. --outputs 2 gives KWin a second screen
# beside it, and Kudari opens on that one. The graphics card of the computer draws, so
# compare only runs on the same computer. Needs kwin_wayland with Xwayland, qdbus6,
# dbus-run-session and python3, and kscreen-doctor for --scale and --refresh.
set -eu
tools=$(cd "$(dirname "$0")" && pwd)
all="kudari yakuake konsole alacritty kitty ghostty contour xterm kwi"
die() { echo "bench: $*" >&2; exit 1; }
# NAME=PATH of a build to compare, with its name checked: it becomes part of names of files.
named() {
    case ${1%%=*} in '' | *[!a-z0-9_]*) die "the name of a build is lower case letters, digits and _, not '${1%%=*}'" ;; esac
    [ -n "${1#*=}" ] || die "--binary ${1%%=*}= needs a path"
    printf '%s' "$1"
}
# The path of the build NAME to compare; the session of KWin has them from the environment.
variant() { printf '%s\n' "${variants:-${KUDARI_BENCH_VARIANTS:-}}" | sed -n "s/^$1=//p" | head -n 1; }
# Builds the commit [NAME=]REV in a worktree of its own, unless an earlier run built it, and
# gives NAME=PATH of the build. The working tree stays as it is.
built() {
    case $1 in *=*) name=${1%%=*} revision=${1#*=} ;; *) name='' revision=$1 ;; esac
    commit=$(git -C "$tools/.." rev-parse --verify --quiet "$revision^{commit}") || die "no commit $revision"
    short=$(printf '%.10s' "$commit")
    if [ -z "$name" ]; then
        case $revision in *[!a-z0-9_]*) name=$short ;; *) name=$revision ;; esac
    fi
    store="${XDG_CACHE_HOME:-$HOME/.cache}/kudari-bench-builds/$commit"
    if [ ! -x "$store/kudari" ]; then
        echo "Building $revision ($short) in $store ..." >&2
        rm -rf "$store/tree"
        mkdir -p "$store"
        git -C "$tools/.." worktree add --detach --quiet "$store/tree" "$commit" || die "could not check out $revision"
        if (cd "$store/tree" && CARGO_TARGET_DIR="$store/target" cargo build --release --locked --quiet); then
            cp "$store/target/release/kudari" "$store/kudari"
        fi
        git -C "$tools/.." worktree remove --force "$store/tree"
        [ -x "$store/kudari" ] || die "could not build $revision"
    fi
    named "$name=$store/kudari"
}
# As the shell of the terminal under test: waits until the window is up, then times each load
# on the monotonic clock, up to the answer of the terminal to a query of the cursor.
if [ "${KUDARI_BENCH_ROLE:-}" = workload ]; then
    # Its errors go to a file of their own: in the terminal, nobody would see them.
    exec python3 "$tools/bench.py" workload "$KUDARI_BENCH_WORK" 2>> "${KUDARI_BENCH_OUT%.txt}.driver"
fi

# As the session of the virtual KWin, which gives it WAYLAND_DISPLAY and DISPLAY: starts each
# terminal in turn and waits for its loads. Messages go to progress.log, failures to failed.
if [ "${KUDARI_BENCH_ROLE:-}" = session ]; then
    # KWin's --scale only enlarges the virtual screen; the scale that programs see is a setting
    # of the screen.
    if [ "$KUDARI_BENCH_SCALE" != 1 ]; then
        output=$(kscreen-doctor -o 2> /dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '/^Output:/ { print $3; exit }')
        if ! kscreen-doctor "output.$output.scale.$KUDARI_BENCH_SCALE" > /dev/null 2>&1; then
            echo "could not scale the screen to $KUDARI_BENCH_SCALE" > "$KUDARI_BENCH_WORK/failed"
            exit 1
        fi
        sleep 1
    fi
    # A rate of its own for the screen, as a mode that kscreen-doctor adds and selects. Only
    # the private KWin of the measurement may get it, never the session of the user.
    refresh=$(cat "$KUDARI_BENCH_WORK/refresh" 2> /dev/null || true)
    if [ -n "$refresh" ]; then
        case $XDG_RUNTIME_DIR in */kudari-bench-run.*) private=1 ;; *) private= ;; esac
        if [ "$WAYLAND_DISPLAY" != kudari-bench ] || [ -z "$private" ]; then
            echo "the rate of the screen is only set in the KWin of the measurement" > "$KUDARI_BENCH_WORK/failed"
            exit 1
        fi
        modes() { kscreen-doctor -o 2> /dev/null | sed 's/\x1b\[[0-9;]*m//g'; }
        output=$(modes | awk '/^Output:/ { print $3; exit }')
        kscreen-doctor "output.$output.addCustomMode.2560.1440.$((refresh * 1000)).full" > /dev/null 2>&1 || true
        sleep 1
        # The mode closest to the rate asked for, such as 143.91 for 144.
        mode=$(modes | grep -o '[0-9]*:2560x1440@[0-9.]*' | awk -F'[:@]' -v want="$refresh" \
            'BEGIN { best = -1 } { apart = $3 - want; if (apart < 0) apart = -apart; if (apart < 1 && (best < 0 || apart < near)) { best = $1; near = apart } } END { if (best >= 0) print best }')
        [ -z "$mode" ] || kscreen-doctor "output.$output.mode.$mode" > /dev/null 2>&1 || true
        sleep 1
        active=$(modes | grep -o '[0-9]*:2560x1440@[0-9.]*\*' | head -n 1 | sed 's/.*@//; s/\*//')
        if [ -z "$active" ] || ! awk -v active="$active" -v want="$refresh" 'BEGIN { exit !(active - want < 1 && want - active < 1) }'; then
            echo "the virtual screen did not take a rate of $refresh Hz but ${active:-none}; see kscreen-doctor -o" > "$KUDARI_BENCH_WORK/failed"
            exit 1
        fi
    fi
    [ -z "${KUDARI_BENCH_SCENARIOS:-}" ] || exec "$tools/bench-scenarios.sh"
fi
if [ "${KUDARI_BENCH_ROLE:-}" = session ]; then
    work=$KUDARI_BENCH_WORK
    say() { echo "$*" >> "$work/progress.log"; }
    fail() { echo "$*" > "$work/failed"; exit 1; }
    # Any other end before the last run, as a command that fails under set -e, is a failure
    # as well, not a measurement with runs missing.
    trap '[ -e "$work/complete" ] || [ -e "$work/failed" ] || echo "the measurement ended early; see the logs in $work" > "$work/failed"' EXIT
    # Drop-down terminals on the session bus, which a call to their name would start instead.
    on_bus() {
        tries=0
        until qdbus6 2> /dev/null | grep -qx " *$1"; do
            tries=$((tries + 1))
            if [ "$tries" -gt 100 ] || ! kill -0 "$pid" 2> /dev/null; then
                fail "$terminal did not start; see $log"
            fi
            sleep 0.1
        done
        sleep 2
        # A terminal that ended meanwhile would leave the name to the bus, which starts the
        # installed one in its place.
        owner=$(qdbus6 org.freedesktop.DBus / org.freedesktop.DBus.GetConnectionUnixProcessID "$1" 2> /dev/null || true)
        [ "$owner" = "$pid" ] || fail "$terminal ended after it started; see $log"
    }
    # The same font and history for all terminals, where --font and --history give them.
    same_font=$(cat "$KUDARI_BENCH_WORK/same-font" 2> /dev/null || true)
    same_family=${same_font%:*} same_size=${same_font##*:}
    same_history=$(cat "$KUDARI_BENCH_WORK/same-history" 2> /dev/null || true)
    # Konsole and Yakuake take them from the default profile of Konsole.
    same_profile() {
        [ -n "$same_font$same_history" ] || return 0
        mkdir -p "$XDG_DATA_HOME/konsole"
        {
            printf '[General]\nName=Bench\nParent=FALLBACK/\n'
            [ -z "$same_font" ] || printf '[Appearance]\nFont=%s,%s,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n' "$same_family" "$same_size"
            [ -z "$same_history" ] || printf '[Scrolling]\nHistoryMode=1\nHistorySize=%s\n' "$same_history"
        } > "$XDG_DATA_HOME/konsole/Bench.profile"
        printf '[Desktop Entry]\nDefaultProfile=Bench.profile\n' >> "$XDG_CONFIG_HOME/konsolerc"
    }
    # The warm-up runs come first, as w1, w2 and so on; the report leaves them out.
    round=1
    while [ "$round" -le $((KUDARI_BENCH_WARMUP + KUDARI_BENCH_RUNS)) ]; do
        if [ "$round" -le "$KUDARI_BENCH_WARMUP" ]; then
            run=w$round title="Warm-up run $round of $KUDARI_BENCH_WARMUP"
        else
            run=$((round - KUDARI_BENCH_WARMUP)) title="Run $((round - KUDARI_BENCH_WARMUP)) of $KUDARI_BENCH_RUNS"
        fi
        # A terminal that always comes first or after the same one would carry what the order
        # does to it, as a cold cache or the heat of the one before, into every run.
        # shellcheck disable=SC2086 # the terminals are words of their own
        for terminal in $(python3 "$tools/bench.py" order "$run" --seed "$KUDARI_BENCH_SEED" $KUDARI_BENCH_TERMINALS); do
            say "$title: $terminal"
            rm -f "$work/go"
            log="$work/$terminal-$run.log"
            export XDG_CONFIG_HOME="$work/config-$terminal-$run" KUDARI_BENCH_OUT="$work/$terminal-$run.txt"
            export KUDARI_BENCH_CPU="$work/$terminal-$run.cpu"
            export XDG_DATA_HOME="$work/share-$terminal-$run" KUDARI_BENCH_ROLE=workload
            mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
            shell="$tools/bench.sh"
            case $terminal in
                kudari | kudari@*)
                    binary=$KUDARI_BENCH_BINARY
                    [ "$terminal" = kudari ] || binary=$(variant "${terminal#kudari@}")
                    printf '[Dialogs]\nFirstRun=false\nConfirmQuit=false\n[Window]\nWidth=100\nHeight=100\n' \
                        > "$XDG_CONFIG_HOME/kudarirc"
                    cat "$work/kudarirc-settings" >> "$XDG_CONFIG_HOME/kudarirc"
                    # The frame times of Qt Quick, on the monotonic clock of the loads,
                    # and in a build with the feature stats its counters ten times a second.
                    # With --perf, perf starts Kudari as its child and samples it: no rights to
                    # trace another process are needed, and only the cycles and the calls in
                    # user space count, which perf_event_paranoid 2 allows.
                    profiler=
                    [ -z "$KUDARI_BENCH_PERF" ] ||
                        profiler="perf record -q -k monotonic -e cycles:u -F 4999 --call-graph fp --user-callchains -o $work/perf-$terminal-$run.data --"
                    # With --qml-profile, qmlprofiler starts Kudari the same way, and hands it
                    # the local socket that it listens on.
                    [ -z "$KUDARI_BENCH_QML" ] ||
                        profiler="$KUDARI_BENCH_QML -o $work/qml-$terminal-$run.qtd"
                    # shellcheck disable=SC2086 # the profiler is words of its own, or none
                    SHELL=$shell QSG_RENDER_TIMING=1 KUDARI_STATS=1 KUDARI_STATS_MS=100 \
                        QT_MESSAGE_PATTERN='%{time boot} %{category} %{message}' \
                        $profiler "$binary" > "$log" 2>&1 &
                    pid=$!
                    if [ -n "$KUDARI_BENCH_PERF$KUDARI_BENCH_QML" ]; then
                        # Kudari itself, which owns the name on the bus and whose threads count.
                        profiler=$pid
                        tries=0
                        until pid=$(pgrep -P "$profiler" | head -n 1) && [ -n "$pid" ]; do
                            tries=$((tries + 1))
                            [ "$tries" -lt 100 ] || fail "the profiler did not start Kudari; see $log"
                            sleep 0.1
                        done
                    fi
                    on_bus io.github.marcjose.kudari
                    qdbus6 io.github.marcjose.kudari /kudari/window io.github.marcjose.kudari.toggleWindowState > /dev/null ||
                        fail "could not open $terminal; see $log"
                    ;;
                yakuake)
                    printf '[Dialogs]\nFirstRun=false\nConfirmQuit=false\n[Window]\nWidth=100\nHeight=100\n[Animation]\nFrames=0\n' \
                        > "$XDG_CONFIG_HOME/yakuakerc"
                    same_profile
                    SHELL=$shell yakuake > "$log" 2>&1 &
                    pid=$!
                    on_bus org.kde.yakuake
                    qdbus6 org.kde.yakuake /yakuake/window toggleWindowState > /dev/null ||
                        fail "could not open $terminal; see $log"
                    ;;
                konsole)
                    same_profile
                    konsole --nofork --hide-menubar --hide-tabbar -e "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
                alacritty)
                    set --
                    [ -z "$same_font" ] || set -- -o "font.normal.family=\"$same_family\"" -o "font.size=$same_size"
                    [ -z "$same_history" ] || set -- "$@" -o "scrolling.history=$same_history"
                    alacritty "$@" -e "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
                kitty)
                    set --
                    [ -z "$same_font" ] || set -- -o "font_family=$same_family" -o "font_size=$same_size"
                    [ -z "$same_history" ] || set -- "$@" -o "scrollback_lines=$same_history"
                    kitty -o confirm_os_window_close=0 "$@" "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
                ghostty)
                    set --
                    [ -z "$same_font" ] || set -- "--font-family=$same_family" "--font-size=$same_size"
                    ghostty --gtk-single-instance=false --confirm-close-surface=false "$@" -e "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
                contour) contour terminal execute "$shell" > "$log" 2>&1 & pid=$! ;;
                kwi)
                    # Settings of its own; a font that kwi does not know as one of fixed width
                    # falls back to the font of the system.
                    {
                        printf '[Behavior]\nConfirmCloseRunning=false\n'
                        [ -z "$same_font" ] ||
                            printf '[Appearance]\nUseSystemFont=false\nFontFamily=%s\nFontPointSize=%s\n' "$same_family" "$same_size"
                        [ -z "$same_history" ] || printf '[Terminal]\nScrollbackLines=%s\n' "$same_history"
                    } > "$XDG_CONFIG_HOME/kwiterminalrc"
                    kwi -e "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
                xterm)
                    set --
                    [ -z "$same_font" ] || set -- -fa "$same_family" -fs "$same_size"
                    [ -z "$same_history" ] || set -- "$@" -sl "$same_history"
                    xterm "$@" -e "$shell" > "$log" 2>&1 &
                    pid=$!
                    ;;
            esac
            # Time for the window to come up and to go full screen.
            sleep 3
            echo "$pid" > "$work/pid"
            touch "$work/go"
            tries=0
            until grep -q '^done' "$KUDARI_BENCH_OUT" 2> /dev/null; do
                tries=$((tries + 1))
                # A terminal that ends or hangs during a load, as one that a flood of titles
                # throws off its display, is named in the report with that load; the others
                # go on.
                if [ "$tries" -gt 600 ] || ! kill -0 "$pid" 2> /dev/null; then
                    kill "$pid" 2> /dev/null || true
                    [ -s "$KUDARI_BENCH_OUT" ] || fail "$terminal did not start its loads; see $log and ${KUDARI_BENCH_OUT%.txt}.driver"
                    say "$title: $terminal ended during a load; see $log"
                    echo "ended" >> "$KUDARI_BENCH_OUT"
                    break
                fi
                sleep 0.5
            done
            kill "$pid" 2> /dev/null || true
            wait "$pid" 2> /dev/null || true
            # perf and qmlprofiler write their data once Kudari has ended.
            if [ "${terminal%%@*}" = kudari ] && [ -n "$KUDARI_BENCH_PERF$KUDARI_BENCH_QML" ]; then
                wait "$profiler" 2> /dev/null || true
            fi
            sleep 1
        done
        round=$((round + 1))
    done
    : > "$work/complete"
    exit 0
fi

binary=
# The builds of Kudari to compare, a line NAME=PATH each, and the commits to build for it.
variants=${KUDARI_BENCH_VARIANTS:-}
revisions=
runs=5
scale=1
loads="plain color unicode frames boxes seq"
keep=
keep_env=
warmup=1
settings=
font=
history=
refresh=
outputs=1
seed=
detail=
perf=
qml_profile=
scenarios=
terminals=
while [ $# -gt 0 ]; do
    case $1 in
        --binary)
            case $2 in
                *=*) variants="$variants$(named "$2")
" ;;
                *) binary=$2 ;;
            esac
            shift 2
            ;;
        --rev)
            [ -n "${2:-}" ] || die "--rev needs a commit, such as main or HEAD~1"
            revisions="$revisions $2"
            shift 2
            ;;
        --runs) runs=$2; shift 2 ;;
        --keep) keep=1; shift ;;
        --scale) scale=$2; shift 2 ;;
        --font)
            case ${2:-} in
                *:*) ;;
                *) die "--font needs FAMILY:SIZE, such as 'DejaVu Sans Mono:10'" ;;
            esac
            printf '%s' "${2##*:}" | grep -qE '^[0-9]+(\.[0-9]+)?$' || die "the size of --font is a number, not '${2##*:}'"
            [ -n "${2%:*}" ] && [ "$(printf '%s' "$2" | wc -l)" -eq 0 ] || die "--font needs the name of a font on one line"
            font=$2
            shift 2
            ;;
        --history)
            printf '%s' "${2:-}" | grep -qE '^[0-9]+$' || die "--history needs a number of lines"
            history=$2
            shift 2
            ;;
        --refresh)
            printf '%s' "${2:-}" | grep -qE '^[1-9][0-9]*$' || die "--refresh needs frames a second, such as 144"
            refresh=$2
            shift 2
            ;;
        --outputs)
            case ${2:-} in 1 | 2) outputs=$2 ;; *) die "--outputs takes 1 or 2" ;; esac
            shift 2
            ;;
        --loads)
            loads=$(echo "$2" | tr ',' ' ')
            for load in $loads; do
                case $load in
                    plain | color | unicode | frames | boxes | seq | partial | idle | typing | burst | scroll | search) ;;
                    titles | osc | bells | queries | combining | query | resize) ;;
                    *) die "no load $load; there are plain, color, unicode, frames, boxes, seq, partial, idle, typing, burst, scroll, search, titles, osc, bells, queries, combining, query and resize" ;;
                esac
            done
            shift 2
            ;;
        --keep-env) keep_env=1; shift ;;
        --warmup) warmup=$2; shift 2 ;;
        --seed) seed=$2; shift 2 ;;
        --detail) detail=1; shift ;;
        --scenarios) scenarios=1; shift ;;
        --perf) perf=1 keep=1; shift ;;
        --qml-profile) qml_profile=1 keep=1; shift ;;
        --set)
            case $2 in
                [A-Za-z]*.[A-Za-z]*=*) ;;
                *) die "--set needs GROUP.KEY=VALUE, such as Terminal.BlinkingCursor=true" ;;
            esac
            [ "$(printf '%s' "$2" | wc -l)" -eq 0 ] || die "--set takes one line"
            settings="$settings$(printf '\n%s' "$2")"
            shift 2
            ;;
        -h | --help) sed -n '4,/^[^#]/s/^# \{0,1\}//p' "$0"; exit 0 ;;
        # A build to compare, which the outer call passes on.
        kudari@*) terminals="$terminals $1"; shift ;;
        *)
            case " $all " in
                *" $1 "*) terminals="$terminals $1"; shift ;;
                *) die "usage: tools/bench.sh [--binary [NAME=]PATH] [--rev [NAME=]REV] [--runs N] [--warmup N] [--seed N] [--loads LOAD,...] [--scale N] [--font FAMILY:SIZE] [--history N] [--refresh HZ] [--outputs 1|2] [--detail] [--scenarios] [--perf] [--qml-profile] [--keep] [--keep-env] [TERMINAL...]; the terminals are: $all" ;;
            esac
            ;;
    esac
done
case $runs in '' | *[!0-9]* | 0) die "--runs needs a number of 1 or more" ;; esac
case $warmup in '' | *[!0-9]*) die "--warmup needs a number of 0 or more" ;; esac
[ -n "$seed" ] || seed=$(od -An -N2 -tu2 /dev/urandom | tr -d ' ')
case $seed in *[!0-9]*) die "--seed needs a number" ;; esac
case $scale in '' | *[!0-9.]* | *.*.* | .* | *.) die "--scale needs a number such as 2 or 1.5" ;; esac
local_build="${CARGO_TARGET_DIR:-$tools/../target}/release/kudari"
# Outside, once: the commits to compare are built, and the builds take the place of kudari.
if [ -z "${KUDARI_BENCH_WORK:-}" ]; then
    for revision in $revisions; do
        variants="$variants$(built "$revision")
"
    done
    if [ -n "$variants" ]; then
        [ -z "$scenarios" ] || die "--scenarios measures one Kudari; compare builds with the loads"
        others=
        # The builds come from the list of variants; one named here as well would run twice.
        for terminal in $terminals; do
            case $terminal in kudari | kudari@*) ;; *) others="$others $terminal" ;; esac
        done
        terminals="$(printf '%s' "$variants" | sed -n 's/^\([a-z0-9_]*\)=.*/ kudari@\1/p' | tr -d '\n')$others"
        [ "$(printf '%s' "$variants" | sed -n 's/=.*//p' | sort | uniq -d)" = "" ] || die "each build to compare needs a name of its own"
    fi
fi
if [ -z "$binary" ]; then
    binary=$(command -v kudari || echo "$local_build")
fi
if [ -z "$terminals" ]; then
    for terminal in $all; do
        if [ "$terminal" = kudari ]; then
            [ -x "$binary" ] && terminals="$terminals kudari"
        elif command -v "$terminal" > /dev/null; then
            terminals="$terminals $terminal"
        fi
    done
fi
for terminal in $terminals; do
    if [ "$terminal" = kudari ]; then
        [ -x "$binary" ] || die "no Kudari at $binary; install it, build it with cargo build --release, or name one with --binary"
    elif [ "${terminal%%@*}" = kudari ]; then
        path=$(variant "${terminal#kudari@}")
        [ -n "$path" ] || die "no build named ${terminal#kudari@}; name one with --binary ${terminal#kudari@}=PATH"
        [ -x "$path" ] || die "no Kudari at $path"
    else
        command -v "$terminal" > /dev/null || die "$terminal is not installed"
    fi
done
[ -n "$terminals" ] || die "none of the terminals is installed: $all"
if [ -n "$scenarios" ]; then
    case $terminals in " kudari") ;; *) [ -z "$terminals" ] || echo "bench: --scenarios measures Kudari only" >&2 ;; esac
    [ -x "$binary" ] || die "no Kudari at $binary; install it, build it with cargo build --release, or name one with --binary"
    terminals=" kudari"
fi

# Outside: a D-Bus session of its own, which ends with the measurement.
if [ -z "${KUDARI_BENCH_WORK:-}" ]; then
    for program in kwin_wayland Xwayland qdbus6 dbus-run-session python3; do
        command -v "$program" > /dev/null || die "needs $program"
    done
    [ "$scale" = 1 ] || command -v kscreen-doctor > /dev/null || die "--scale needs kscreen-doctor"
    [ -z "$perf" ] || command -v perf > /dev/null || die "--perf needs perf"
    [ -z "$perf" ] || [ -z "$scenarios" ] || die "--perf profiles the loads, not the scenarios"
    [ -z "$qml_profile" ] || [ -z "$perf$scenarios" ] || die "--qml-profile goes neither with --perf nor with --scenarios"
    # Without the debug service, Kudari leaves -qmljsdebugger alone, and qmlprofiler would wait.
    [ -z "$qml_profile" ] || nm -D --undefined-only "$binary" 2>/dev/null | grep -q QQmlDebuggingEnabler ||
        die "--qml-profile needs a build with the feature qml-profile: cargo build --release --features qml-profile,stats"
    # The data of the chosen loads, up to some 300 MB with all of them, and the logs; kept only
    # when the measurement fails.
    work=$(mktemp -d "${TMPDIR:-/tmp}/kudari-bench.XXXXXX")
    trap 'rm -rf "$work"; exit 1' INT TERM
    # The loads that type and scroll do so through the fake input of KWin, which allows a
    # program that a desktop file names; tests/gui/run.sh uses the same tool.
    case " $loads " in
        *" typing "* | *" burst "* | *" scroll "* | *" search "* | *" resize "*)
            for program in wayland-scanner cc; do
                command -v "$program" > /dev/null || die "the loads typing, burst, scroll, search and resize need $program"
            done
            if ! { wayland-scanner client-header "$tools/../tests/gui/fake-input.xml" "$work/fake-input-client.h" &&
                wayland-scanner private-code "$tools/../tests/gui/fake-input.xml" "$work/fake-input-code.c" &&
                cc -O1 -I"$work" "$tools/../tests/gui/input.c" "$tools/../tests/gui/input_kwin.c" "$work/fake-input-code.c" -lwayland-client -lm -o "$work/input"; }; then
                die "could not build the fake input of tests/gui"
            fi
            mkdir -p "$work/data/applications"
            printf '[Desktop Entry]\nType=Application\nName=Kudari bench input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
                "$work/input" > "$work/data/applications/kudari-bench-input.desktop"
            ;;
    esac
    echo "Terminals:$terminals; Kudari: $binary; $runs runs; scale $scale"
    # The variables that would change Qt, the drivers or what gets loaded, by name only.
    variables=$(env | grep -oE '^(QT|QSG|QML|MESA|LIBGL|__GL|KWIN|LD)_[A-Za-z0-9_]*=' | tr -d = | sort -u | tr '\n' ' ')
    unset_variables=
    if [ -z "$keep_env" ]; then
        for variable in $variables; do unset_variables="$unset_variables -u $variable"; done
    fi
    # The Kudari measured, or each build to compare as NAME=PATH.
    set --
    case " $terminals " in *" kudari "*) set -- "$binary" ;; esac
    while IFS= read -r line; do
        [ -z "$line" ] || set -- "$@" "$line"
    done << VARIANTS
$variants
VARIANTS
    # The same font and history for all terminals: for Kudari as settings, for the session and
    # the report in files of their own.
    if [ -n "$font" ]; then
        settings="$settings$(printf '\nTerminal.FontFamily=%s\nTerminal.FontSize=%s' "${font%:*}" "${font##*:}")"
        printf '%s\n' "$font" > "$work/same-font"
    fi
    if [ -n "$history" ]; then
        settings="$settings$(printf '\nTerminal.HistoryLines=%s' "$history")"
        printf '%s\n' "$history" > "$work/same-history"
    fi
    # The screen: its rate, and a second one, which Kudari opens on.
    [ -z "$refresh" ] || printf '%s\n' "$refresh" > "$work/refresh"
    if [ "$outputs" = 2 ]; then
        settings="$settings$(printf '\nWindow.Screen=2')"
        printf '2\n' > "$work/outputs"
    fi
    # The settings for Kudari, one a line as given, and as lines of its kudarirc; KConfig
    # joins groups named twice. A value may hold spaces, so the lines split only at newlines.
    printf '%s\n' "$settings" | sed '/^$/d' > "$work/settings"
    while IFS= read -r setting; do
        printf '[%s]\n%s\n' "${setting%%.*}" "${setting#*.}"
    done < "$work/settings" > "$work/kudarirc-settings"
    # shellcheck disable=SC2086 # the variables are words of their own
    python3 "$tools/bench.py" environment "$work" "$@" --local "$local_build" \
        --variables "$(echo $variables | tr ' ' ',')" ${keep_env:+--keep-env} \
        --runs "$runs" --warmup "$warmup" --seed "$seed"
    echo "Making the data ..."
    # shellcheck disable=SC2086 # one load a word
    python3 "$tools/bench.py" data "$work" $loads
    # The bus and the portals it starts complain about what the virtual session lacks; that
    # goes to a file, and the measurement itself writes to file descriptor 3.
    # Qt's own render loop and backend, whatever the environment sets. A Kudari or Yakuake
    # that the bus would start finds neither the settings nor the services of the user.
    # shellcheck disable=SC2086 # the terminals and the variables are words of their own
    if env -u WAYLAND_DISPLAY -u DISPLAY -u QSG_RENDER_LOOP -u QT_QUICK_BACKEND -u QSG_RHI_BACKEND $unset_variables \
        XDG_CONFIG_HOME=/nonexistent XDG_DATA_HOME=/nonexistent KUDARI_BENCH_WORK="$work" KUDARI_BENCH_VARIANTS="$variants" \
        dbus-run-session -- "$0" --binary "$binary" --runs "$runs" --warmup "$warmup" --seed "$seed" --scale "$scale" \
        --loads "$(echo $loads | tr " " ",")" ${scenarios:+--scenarios} ${perf:+--perf} ${qml_profile:+--qml-profile} $terminals \
        < /dev/null 3>&2 2> "$work/dbus.log"; then
        if [ -n "$scenarios" ]; then
            python3 "$tools/bench.py" scenarios "$work"
        else
            python3 "$tools/bench.py" report "$work" $terminals ${detail:+--detail}
        fi
        if [ -n "$keep" ]; then echo "The data and the logs are in $work"; else rm -rf "$work"; fi
    else
        die "the measurement failed; its files are in $work"
    fi
    exit
fi

# Inside the D-Bus session: the virtual KWin, which runs this script as its session.
work=$KUDARI_BENCH_WORK
exec 2>&3 3>&-
# The path of a Wayland socket stays below 108 bytes only in a short directory.
base=${TMPDIR:-/tmp}
[ "${#base}" -le 40 ] || base=/tmp
XDG_RUNTIME_DIR=$(mktemp -d "$base/kudari-bench-run.XXXXXX")
export XDG_RUNTIME_DIR XDG_CACHE_HOME="$work/cache"
# A window rule of KWin puts every normal window full screen, those of terminals without an
# option for it as well. Kudari and Yakuake fill the screen through their own settings.
export XDG_CONFIG_HOME="$work/kwin"
mkdir -p "$XDG_CONFIG_HOME"
printf '[General]\ncount=1\nrules=1\n\n[1]\nDescription=full screen\nfullscreen=true\nfullscreenrule=2\ntypes=1\nwmclassmatch=0\n' \
    > "$XDG_CONFIG_HOME/kwinrulesrc"
export QT_QPA_PLATFORM=wayland QT_FORCE_STDERR_LOGGING=1
export KUDARI_BENCH_RUNS="$runs" KUDARI_BENCH_TERMINALS="$terminals" KUDARI_BENCH_BINARY="$binary"
export KUDARI_BENCH_LOADS="$loads" KUDARI_BENCH_SCALE="$scale" KUDARI_BENCH_WARMUP="$warmup" KUDARI_BENCH_SEED="$seed"
export KUDARI_BENCH_SCENARIOS="$scenarios" KUDARI_BENCH_PERF="$perf"
# The qmlprofiler of the Qt that Kudari uses, for --qml-profile.
KUDARI_BENCH_QML=
if [ -n "$qml_profile" ]; then
    KUDARI_BENCH_QML=$("${QMAKE:-qmake6}" -query QT_HOST_BINS 2>/dev/null)/qmlprofiler
    [ -x "$KUDARI_BENCH_QML" ] || KUDARI_BENCH_QML=$(command -v qmlprofiler || echo /usr/lib/qt6/bin/qmlprofiler)
    [ -x "$KUDARI_BENCH_QML" ] || die "--qml-profile needs qmlprofiler of Qt"
fi
export KUDARI_BENCH_QML
: > "$work/progress.log"
tail -f "$work/progress.log" &
progress=$!
trap 'kill "$progress" 2> /dev/null; rm -rf "$XDG_RUNTIME_DIR"' EXIT
# KWin finds the desktop file of the fake input among its data.
outputs=$(cat "$work/outputs" 2> /dev/null || echo 1)
KUDARI_BENCH_ROLE=session XDG_DATA_HOME="$work/data" kwin_wayland --virtual --xwayland --no-lockscreen --socket=kudari-bench \
    --width 2560 --height 1440 --output-count "$outputs" --scale "$scale" --exit-with-session "$tools/bench.sh" \
    > "$work/kwin.log" 2>&1 || true
sleep 0.5
if [ -e "$work/failed" ]; then
    die "$(cat "$work/failed")"
fi
grep -q . "$work/progress.log" || die "KWin did not start the measurement; see $work/kwin.log"
[ -e "$work/complete" ] || die "the measurement ended early; its files are in $work"
