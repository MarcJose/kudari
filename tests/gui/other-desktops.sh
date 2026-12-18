#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Runs Kudari on desktops other than Plasma: labwc has the layer shell, as COSMIC and Sway do,
# and Weston lacks it, as GNOME does. Kudari has to start there, say what is missing, and open
# and close its window when it is started again. Nothing touches the desktop or the
# configuration of the user.
#
#   cargo build --features test-hooks
#   tests/gui/other-desktops.sh [path/to/kudari]
#
# Needs weston, labwc, qdbus6 and dbus-run-session.
set -u

here=$(cd "$(dirname "$0")" && pwd)
binary=${1:-${CARGO_TARGET_DIR:-$here/../../target}/debug/kudari}
if [ ! -x "$binary" ]; then
    echo "No Kudari at $binary; build it with: cargo build --features test-hooks" >&2
    exit 2
fi
for program in weston labwc qdbus6 dbus-run-session; do
    command -v "$program" > /dev/null || { echo "$program is missing" >&2; exit 2; }
done
if [ -z "${KUDARI_DESKTOP_TEST:-}" ]; then
    # Each desktop gets a bus of its own, on which no service of another one is left.
    status=0
    for desktop in weston labwc; do
        report=$(mktemp)
        timeout --kill-after=10s 3m env -u WAYLAND_DISPLAY -u DISPLAY KUDARI_DESKTOP_TEST=$desktop \
            XDG_CONFIG_HOME=/nonexistent XDG_DATA_HOME=/nonexistent \
            dbus-run-session -- "$0" "$binary" > "$report" 2>&1 < /dev/null || status=1
        grep -E '^(ok|FAIL|[0-9]+ checks|Error in)' "$report"
        # One that ended before its last line did not check everything.
        grep -qE '^[0-9]+ checks' "$report" || { echo "The test on $desktop did not end; its last output:"; tail -n 30 "$report"; }
        rm -f "$report"
    done
    exit "$status"
fi

desktop=$KUDARI_DESKTOP_TEST
work=$(mktemp -d)
compositor=
kudari=
finish() {
    kill "$kudari" "$compositor" 2>/dev/null
    wait "$kudari" "$compositor" 2>/dev/null
    rm -rf "$work"
}
trap finish EXIT
trap 'exit 2' INT TERM
mkdir -p "$work/home" "$work/config"
mkdir -m 700 "$work/run"
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache"
export XDG_RUNTIME_DIR="$work/run" SHELL=/bin/sh LC_ALL=C.UTF-8
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software QT_FORCE_STDERR_LOGGING=1

if [ "$desktop" = weston ]; then
    weston --backend=headless --renderer=pixman --socket=wayland-0 --idle-time=0 > "$work/compositor.log" 2>&1 &
else
    WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 labwc > "$work/compositor.log" 2>&1 &
fi
compositor=$!
export WAYLAND_DISPLAY=wayland-0

checks=0
failures=0
check() { # name, expected, actual
    checks=$((checks + 1))
    if [ "$2" = "$3" ]; then
        echo "ok    $desktop: $1"
    else
        echo "FAIL  $desktop: $1: expected [$2], got [$3]"
        failures=$((failures + 1))
    fi
}
service=io.github.marcjose.kudari
hook() { hook_method=$1; shift; qdbus6 "$service" /kudari/test "$service.Test.$hook_method" "$@"; }
# Runs a command until it prints $1, for up to ten seconds, and prints the last it printed.
until_prints() { # expected, command...
    expected=$1; shift
    tries=0
    until printed=$("$@" 2>/dev/null); [ "$printed" = "$expected" ] || [ "$tries" -ge 100 ]; do
        tries=$((tries + 1))
        sleep 0.1
    done
    printf '%s' "$printed"
}
listening() { [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && echo yes; }
if [ "$(until_prints yes listening)" != yes ]; then
    echo "Error in startup: $desktop did not start"
    tail -n 20 "$work/compositor.log"
    exit 1
fi
# A call to a name nobody owns would start a Kudari from the service files, so it has to be
# on the bus first.
on_bus() { qdbus6 | grep -q "^ *$service\$" && echo yes || echo no; }
start() {
    "$binary" > "$work/kudari.log" 2>&1 &
    kudari=$!
    if [ "$(until_prints yes on_bus)" != yes ] || [ "$(until_prints true hook Started)" != true ]; then
        echo "Error in startup: Kudari did not appear on the bus"
        tail -n 20 "$work/kudari.log"
        exit 1
    fi
    hook Settle 300 10000 > /dev/null
}
quit() {
    hook Trigger file_quit
    until_prints no on_bus > /dev/null
    wait "$kudari"
}
state() { hook State | cut -d' ' -f1; }
# Which of the texts a screen reader finds.
says() { # text...
    read_out=$(hook Accessible)
    for text in "$@"; do
        case $read_out in *"$text"*) printf 'yes ' ;; *) printf 'no ' ;; esac
    done
}

placed=$([ "$desktop" = labwc ] && echo yes || echo no)
start
check "the first start opens the window" visible=1 "$(until_prints visible=1 state)"
check "the welcome says how to get a shortcut, and offers none" "yes no " \
    "$(says 'runs the command “kudari”' 'You can pick another one now')"
check "the welcome says where the window opens only if the desktop decides that" \
    "$([ "$placed" = yes ] && echo no || echo yes) " "$(says 'This desktop decides where the window opens')"
kill "$kudari"
wait "$kudari" 2>/dev/null
kudari=

printf '[Dialogs]\nFirstRun=false\nConfirmQuit=false\n' > "$work/config/kudarirc"
until_prints no on_bus > /dev/null
start
check "a later start keeps the window hidden" visible=0 "$(state)"
# What the welcome advises: the key of the desktop starts Kudari again.
"$binary" 2> /dev/null
check "starting Kudari again opens the window" visible=1 "$(until_prints visible=1 state)"
"$binary" 2> /dev/null
check "starting it once more closes the window" visible=0 "$(until_prints visible=0 state)"
hook Trigger options_configure
check "the settings open" true "$(until_prints true hook Property Width visible)"
check "the settings offer a position only where Kudari chooses it" \
    "$([ "$placed" = yes ] && echo true)" "$(hook Property Position visible)"
quit
check "quitting ends the program" 0 "$?"
check "the QML reports no errors" "" "$(grep -E 'qrc:.*(Error|is not)' "$work/kudari.log")"

echo "$checks checks, $failures failed"
[ "$failures" -eq 0 ]
