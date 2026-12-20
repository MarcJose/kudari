#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Runs Kudari on desktops other than Plasma: Sway, niri, Hyprland and labwc, which have the layer
# shell, and Weston, which lacks it, as GNOME does. Kudari has to start there, say what is
# missing, open and close its window when it is started again, get the keyboard from the program
# that had it, follow the mouse, open on the screen in use, take the look of the desktop, and blur
# what is behind it where the desktop can. Nothing touches the desktop or the configuration of the user.
#
#   cargo build --features test-hooks
#   tests/gui/other-desktops.sh [path/to/kudari [desktop...]]
#
# Needs the desktops, foot, wtype, wlr-randr, swaybg, grim, python3, qdbus6, dbus-run-session,
# gsettings with dconf, xdg-desktop-portal-gtk, wayland-scanner, a C compiler and the protocols of
# wlroots. Hyprland needs a graphics card,
# too, and is left out without a device for one.
set -u

here=$(cd "$(dirname "$0")" && pwd)
binary=${1:-${CARGO_TARGET_DIR:-$here/../../target}/debug/kudari}
if [ ! -x "$binary" ]; then
    echo "No Kudari at $binary; build it with: cargo build --features test-hooks" >&2
    exit 2
fi
if [ -z "${KUDARI_DESKTOP_TEST:-}" ]; then
    [ $# -gt 0 ] && shift
    if [ $# -eq 0 ]; then
        set -- weston labwc sway niri
        if [ -n "$(find /dev/dri -name 'renderD*' 2> /dev/null)" ]; then
            set -- "$@" hyprland
        else
            echo "skip  hyprland: it needs a graphics card"
        fi
    fi
    for program in "$@" foot wtype wlr-randr swaybg grim python3 qdbus6 dbus-run-session gsettings wayland-scanner cc; do
        [ "$program" = hyprland ] && program=Hyprland
        command -v "$program" > /dev/null || { echo "$program is missing" >&2; exit 2; }
    done
    # All at the same time. Each desktop gets a bus of its own, on which no service of another one
    # is left.
    reports=$(mktemp -d)
    here=$(cd "$(dirname "$0")" && pwd)
    protocol=/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml
    { wayland-scanner client-header "$protocol" "$reports/virtual-pointer-client.h" \
        && wayland-scanner private-code "$protocol" "$reports/virtual-pointer-code.c" \
        && cc -O1 -I"$reports" "$here/virtual_pointer.c" "$reports/virtual-pointer-code.c" -lwayland-client \
            -o "$reports/pointer"; } || exit 2
    export KUDARI_POINTER="$reports/pointer"
    for desktop in "$@"; do
        timeout --kill-after=10s 4m env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK \
            -u HYPRLAND_INSTANCE_SIGNATURE -u NIRI_SOCKET KUDARI_DESKTOP_TEST="$desktop" \
            XDG_CONFIG_HOME=/nonexistent XDG_DATA_HOME=/nonexistent \
            dbus-run-session -- "$0" "$binary" > "$reports/$desktop" 2>&1 < /dev/null || touch "$reports/failed" &
    done
    wait
    for desktop in "$@"; do
        grep -E '^(ok|FAIL|[0-9]+ checks|Error in)' "$reports/$desktop"
        # One that ended before its last line did not check everything.
        grep -qE '^[0-9]+ checks' "$reports/$desktop" || {
            echo "The test on $desktop did not end; its last output:"
            tail -n 30 "$reports/$desktop"
            touch "$reports/failed"
        }
    done
    status=0
    [ -e "$reports/failed" ] && status=1
    rm -rf "$reports"
    exit "$status"
fi

desktop=$KUDARI_DESKTOP_TEST
work=$(mktemp -d)
compositor=
outer=
keyboard=
mouse=
other=
wallpaper=
kudari=
finish() {
    # Word splitting leaves out what never started.
    # shellcheck disable=SC2086
    kill $kudari $other $wallpaper $keyboard $mouse $compositor $outer 2>/dev/null
    # shellcheck disable=SC2086
    wait $kudari $other $wallpaper $keyboard $mouse $compositor $outer 2>/dev/null
    rm -rf "$work"
}
trap finish EXIT
trap 'exit 2' INT TERM
mkdir -p "$work/home" "$work/config"
mkdir -m 700 "$work/run"
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache"
export XDG_RUNTIME_DIR="$work/run" SHELL=/bin/sh LC_ALL=C.UTF-8
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software QT_FORCE_STDERR_LOGGING=1

# The services of the session get the folders of the test, also those that a desktop starts itself.
mkdir -p "$work/config/xdg-desktop-portal"
printf '[preferred]\ndefault=gtk\n' > "$work/config/xdg-desktop-portal/portals.conf"
export XDG_CURRENT_DESKTOP="$desktop"
dbus-update-activation-environment HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR XDG_CURRENT_DESKTOP

export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
mkdir -p "$work/config/sway" "$work/config/niri" "$work/config/hypr"
# The next socket of a desktop that is not $1, once something listens there.
display() { # known socket
    tries=0
    while [ "$tries" -lt 150 ]; do
        for socket in "$XDG_RUNTIME_DIR"/wayland-?; do
            if [ -S "$socket" ] && [ "${socket##*/}" != "$1" ]; then
                echo "${socket##*/}"
                return
            fi
        done
        tries=$((tries + 1))
        sleep 0.1
    done
}
# These have no mode without a screen, so they run in a window of labwc.
inside() { # command...
    labwc > "$work/outer.log" 2>&1 &
    outer=$!
    outside=$(display none)
    WAYLAND_DISPLAY=$outside "$@" > "$work/compositor.log" 2>&1 &
}
outside=none
case $desktop in
weston) weston --backend=headless --renderer=pixman --idle-time=0 > "$work/compositor.log" 2>&1 & ;;
labwc) WLR_HEADLESS_OUTPUTS=2 labwc > "$work/compositor.log" 2>&1 & ;;
sway)
    printf 'output HEADLESS-1 position 0 0\noutput HEADLESS-2 mode --custom 1600x900 position 1280 0\n' \
        > "$work/config/sway/config"
    WLR_HEADLESS_OUTPUTS=2 sway > "$work/compositor.log" 2>&1 &
    ;;
niri)
    echo 'hotkey-overlay { skip-at-startup; }' > "$work/config/niri/config.kdl"
    inside niri
    ;;
hyprland)
    # The keys of wtype have codes of their own, so Hyprland has to go by what they mean.
    cat > "$work/config/hypr/hyprland.lua" << 'END'
hl.monitor({ output = "", mode = "1280x720", position = "0x0", scale = 1 })
hl.monitor({ output = "SECOND", mode = "1600x900", position = "1280x0", scale = 1 })
hl.config({ input = { resolve_binds_by_sym = true } })
END
    export WLR_RENDERER=gles2
    # The test may run as root in a container.
    inside env HYPRLAND_NO_CRASHREPORTER=1 Hyprland --i-am-really-stupid
    ;;
esac
compositor=$!
WAYLAND_DISPLAY=$(display "$outside")
export WAYLAND_DISPLAY
if [ -z "$WAYLAND_DISPLAY" ]; then
    echo "Error in startup: $desktop did not start"
    tail -n 20 "$work/compositor.log"
    exit 1
fi
dbus-update-activation-environment WAYLAND_DISPLAY
# The programs of a session learn from these where their desktop listens. The size is that of all
# screens together; of two, the second is larger and to the right of the first.
screens=no
width=1280
height=720
case $desktop in
sway)
    SWAYSOCK=$(echo "$XDG_RUNTIME_DIR"/sway-ipc.*)
    export SWAYSOCK
    screens=yes
    ;;
labwc)
    wlr-randr --output HEADLESS-1 --pos 0,0 --output HEADLESS-2 --custom-mode 1600x900 --pos 1280,0
    screens=yes
    ;;
niri)
    NIRI_SOCKET=$(echo "$XDG_RUNTIME_DIR"/niri.*)
    export NIRI_SOCKET
    ;;
hyprland)
    HYPRLAND_INSTANCE_SIGNATURE=$(ls "$XDG_RUNTIME_DIR/hypr")
    export HYPRLAND_INSTANCE_SIGNATURE
    hyprctl output create headless SECOND > /dev/null
    screens=yes
    ;;
esac
if [ "$screens" = yes ]; then
    width=2880
    height=900
fi
pointer() { "$KUDARI_POINTER" "$width" "$height" "$@"; }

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
active() { hook State | cut -d' ' -f2; }
# Which of the texts a screen reader finds.
says() { # text...
    read_out=$(hook Accessible)
    for text in "$@"; do
        case $read_out in *"$text"*) printf 'yes ' ;; *) printf 'no ' ;; esac
    done
}

# How Sway shows the windows of Kudari but for the main one.
dialogs() {
    swaymsg -t get_tree | python3 -c '
import json, sys

def walk(node):
    if node.get("app_id") == "io.github.marcjose.kudari":
        print(node["type"])
    for child in node["nodes"] + node["floating_nodes"]:
        walk(child)

walk(json.load(sys.stdin))'
}
# On which layer the window is, where the desktop tells that.
layer() {
    case $desktop in
    niri) niri msg --json layers | grep -oE '"layer":"[A-Za-z]+"' | cut -d'"' -f4 ;;
    hyprland) hyprctl layers | awk '/Layer level/ { level = $3 } /namespace: kudari/ { print level == 1 ? "Bottom" : "Top" }' ;;
    esac
}
copied_length() { hook Clipboard | cut -d'|' -f1; }

placed=$([ "$desktop" = weston ] && echo no || echo yes)
# What the user chose in the settings of the desktop.
look() { # light or dark, accent color, size of the font in terminals
    gsettings set org.gnome.desktop.interface accent-color "$2"
    gsettings set org.gnome.desktop.interface monospace-font-name "$mono $3"
    gsettings set org.gnome.desktop.interface color-scheme "prefer-$1"
}
# The colors of the terminal and of the border, and the font.
looks() { echo "$(hook TerminalBackground) $(hook Property windowBorder color) $(hook Property terminal termFont | cut -d, -f1,2)"; }
mono=$(fc-match -f '%{family[0]}' monospace)
look dark orange 14
start
check "Kudari has the look of the desktop" "#141618 #ed5b00 $mono,14" "$(until_prints "#141618 #ed5b00 $mono,14" looks)"
look light purple 10
check "and follows it at once" "#ffffff #9141ac $mono,10" "$(until_prints "#ffffff #9141ac $mono,10" looks)"
check "the first start opens the window" visible=1 "$(until_prints visible=1 state)"
# Where Kudari knows the configuration of the desktop, it shows the line for it.
case $desktop in
sway | niri | hyprland) advice='and F12 opens the window' ;;
*) advice='runs the command “kudari”' ;;
esac
check "the welcome says how to get a shortcut, and offers none" "yes no " \
    "$(says "$advice" 'You can pick another one now')"
if [ "$advice" = 'and F12 opens the window' ]; then
    line=$(hook Property hintLine text)
    check "the button copies the line" "1 ${#line}" "$(hook Click hintCopy) $(until_prints "${#line}" copied_length)"
    case $desktop in
    sway)
        file=$work/config/sway/config
        echo "$line" >> "$file"
        swaymsg -q reload
        ;;
    niri)
        file=$work/config/niri/config.kdl
        # niri has no shortcuts for virtual keyboards. A key that its window in labwc gets counts as
        # one of a real keyboard, but by its code, and the first one of wtype is that of Escape.
        printf 'binds {\n%s\n%s\n}\n' "$line" "$(echo "$line" | sed 's/^F12 /Escape /')" >> "$file"
        niri msg action load-config-file
        ;;
    hyprland)
        file=$work/config/hypr/hyprland.lua
        echo "$line" >> "$file"
        hyprctl reload > /dev/null
        ;;
    esac
    check "the welcome names the file" "yes " "$(says "$file")"
fi
case $desktop in
sway) check "the welcome has a place of its own" floating_con "$(until_prints floating_con dialogs)" ;;
niri | hyprland) check "the window is below the welcome" Bottom "$(until_prints Bottom layer)" ;;
esac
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
if [ -n "${line:-}" ]; then
    press_key() {
        if [ "$desktop" = niri ]; then
            WAYLAND_DISPLAY=$outside wtype -s 300 -k F12 -s 100
        else
            wtype -k F12
        fi
    }
    press_key
    check "the line of the welcome makes F12 open the window" visible=1 "$(until_prints visible=1 state)"
    press_key
    check "and close it again" visible=0 "$(until_prints visible=0 state)"
fi
show() {
    "$binary" 2> /dev/null
    until_prints visible=1 state > /dev/null
    hook Settle 300 5000 > /dev/null
}
show
blur=$(case $desktop in niri | hyprland) echo yes ;; *) echo no ;; esac)
if [ "$blur" = yes ]; then
    # Wide stripes of black and white shine through the window, with edges that a blur softens.
    python3 -c '
import sys

row = b"".join((b"\xff" if x // 64 % 2 else b"\0") * 3 for x in range(1280))
sys.stdout.buffer.write(b"P6 1280 720 255\n" + row * 720)' > "$work/stripes.ppm"
    swaybg -m fill -i "$work/stripes.ppm" > /dev/null 2>&1 &
    wallpaper=$!
    # How the edges look at a height in the picture, where the window has no text.
    edges() { # height
        grim -t ppm "$work/screen.ppm" && python3 -c '
import sys

_, size, _, pixels = open(sys.argv[1], "rb").read().split(b"\n", 3)
start = int(size.split()[0]) * int(sys.argv[2])
row = [pixels[3 * (start + x)] for x in range(300, 900)]
step = max(abs(one - other) for one, other in zip(row, row[1:]))
print("none" if max(row) - min(row) < 64 else "sharp" if step > 100 else "soft")' "$work/screen.ppm" "$1"
    }
    check "the stripes are behind the window" sharp "$(until_prints sharp edges 650)"
    hook SetSetting Opacity 50
    check "a translucent window blurs them" soft "$(until_prints soft edges 150)"
    hook SetSetting Blur false
    check "the setting stops that at once" sharp "$(until_prints sharp edges 150)"
    hook SetSetting Blur true
    check "and starts it again" soft "$(until_prints soft edges 150)"
    hook SetSetting Opacity 100
    check "nothing shines through an opaque window" none "$(until_prints none edges 150)"
    kill "$wallpaper"
    wallpaper=
fi
hook Trigger edit-profile
check "the settings open at the page of the terminal" true "$(until_prints true hook Property Opacity visible)"
check "which offers the blur only where the desktop can" "$([ "$blur" = yes ] && echo true)" "$(hook Property Blur visible)"
# An open window of the settings keeps its page, so the next one needs another start. With a
# platform theme of the user for Qt, the look is up to that.
quit
look dark orange 14
export QT_QPA_PLATFORMTHEME=kde
start
check "a platform theme of the user comes first" "#ffffff #3daee9" "$(looks | cut -d' ' -f1,2)"
unset QT_QPA_PLATFORMTHEME
look light purple 10
# The settings open above the window, which is there already.
show
hook Trigger options_configure
check "the settings open" true "$(until_prints true hook Property Width visible)"
check "the settings offer a position only where Kudari chooses it" \
    "$([ "$placed" = yes ] && echo true)" "$(hook Property Position visible)"
case $desktop in
niri | hyprland) check "the window is below the settings" Bottom "$(until_prints Bottom layer)" ;;
esac
if [ "$desktop" = sway ]; then
    check "the settings float, so that they can lie above the window" floating_con "$(until_prints floating_con dialogs)"
fi

# Who hears the keyboard and the mouse. Weston takes neither from programs.
if [ "$desktop" != weston ]; then
    if [ "$desktop" = niri ]; then
        # As large as its window in labwc, which settles only after the start.
        size=$(niri msg --json focused-output | python3 -c 'import json, sys; at = json.load(sys.stdin)["logical"]; print(at["width"], at["height"])')
        width=${size% *}
        height=${size#* }
    fi
    # The same holds for the mouse, which is on the first screen, below the window of Kudari.
    pointer stay 640 600 &
    mouse=$!
    # A desktop without a keyboard gives nobody the focus, so one stays connected.
    wtype -s 300000 &
    keyboard=$!
    type_line() { wtype "$1" && wtype -k Return; }
    # A program that writes down what it hears.
    other_program() { # file
        foot sh -c "touch '$1'; while read -r line; do echo \"\$line\" >> '$1'; done" > /dev/null 2>&1 &
        other=$!
        there() { [ -e "$1" ] && echo yes; }
        until_prints yes there "$1" > /dev/null
        hook Settle 300 5000 > /dev/null
    }
    heard() { tr '\n' ' ' < "$1"; }
    terminal_says() { hook AccessibleText | grep -o "$1" | tail -n 1; }

    quit
    other_program "$work/first"
    start
    type_line one
    check "another program has the keyboard" "one " "$(until_prints "one " heard "$work/first")"
    "$binary" 2> /dev/null
    until_prints visible=1 state > /dev/null
    hook Settle 300 5000 > /dev/null
    # shellcheck disable=SC2016
    type_line 'echo typed-$((40+2))'
    check "the window gets the keyboard as it opens" typed-42 "$(until_prints typed-42 terminal_says typed-42)"
    check "the other program hears nothing of that" "one " "$(heard "$work/first")"
    "$binary" 2> /dev/null
    until_prints visible=0 state > /dev/null
    hook Settle 300 5000 > /dev/null
    type_line two
    check "closing it gives the keyboard back" "one two " "$(until_prints "one two " heard "$work/first")"
    "$binary" 2> /dev/null
    until_prints visible=1 state > /dev/null
    hook Settle 300 5000 > /dev/null
    first=$other
    other_program "$work/second"
    takes="a window that opens takes the keyboard"
    if [ "$desktop" = hyprland ]; then
        # There it stays with a surface of the layer shell until the user clicks.
        takes="a click on another window gives it the keyboard"
        pointer click 1000 600 272 1
        until_prints active=0 active > /dev/null
    fi
    type_line three
    check "$takes" "three " "$(until_prints "three " heard "$work/second")"
    check "Kudari stays open meanwhile" visible=1 "$(state)"
    pointer click 300 100 272 1
    check "a click on the window gives it the keyboard" active=1 "$(until_prints active=1 active)"
    pointer click 1000 600 272 1
    check "a click elsewhere takes it away" active=0 "$(until_prints active=0 active)"
    kill "$first" "$other"
    other=
    pointer click 300 100 272 1
    until_prints active=1 active > /dev/null

    # Each row has a number of three digits, so that the word at a place tells the row.
    type_line "clear; i=100; while [ \$i -lt 300 ]; do echo line\$i; i=\$((i+1)); done"
    until_prints line299 terminal_says line299 > /dev/null
    hook Settle 300 5000 > /dev/null
    copied() {
        hook Trigger edit_copy
        hook Clipboard
    }
    # The number of the row at 100 pixels from the top. The wait keeps two clicks from counting
    # as more of the same.
    row() {
        sleep 0.6
        pointer click 90 100 272 2
        copied | grep -oE '^7.line[0-9]+$' | tail -c 4
    }
    first=$(row)
    number() { echo "$1" | grep -qxE '2[0-9][0-9]' && echo yes; }
    check "a double click selects a word" yes "$(number "$first")"
    sleep 0.6
    pointer drag 90 60 90 160
    more() { [ "$(copied | head -n 1 | cut -d'|' -f1)" -gt 30 ] && echo yes; }
    check "dragging selects lines" yes "$(until_prints yes more)"
    pointer wheel 90 100 -5
    hook Settle 300 5000 > /dev/null
    check "a notch of the wheel scrolls up by three lines" 15 $((first - $(row)))
    pointer wheel 90 100 2
    hook Settle 300 5000 > /dev/null
    check "and down again" 9 $((first - $(row)))
    tall() { hook State | grep -o 'height=.*' | cut -d= -f2; }
    before=$(tall)
    pointer drag 640 $((before - 2)) 640 $((before + 98))
    grown() { [ "$(tall)" -gt $((before + 80)) ] && echo yes; }
    check "dragging the lower edge makes the window taller" yes "$(until_prints yes grown)"
    hook SetSetting Height 50
fi

# The window takes half of the height, which tells the size it has.
if [ "$screens" = yes ]; then
    use() { # number of the screen
        case $desktop in
        hyprland) hyprctl dispatch "hl.dsp.focus({ monitor = \"$([ "$1" = 1 ] && echo WAYLAND-1 || echo SECOND)\" })" > /dev/null ;;
        *) pointer move $(($1 * 1280 - 640)) 650 ;;
        esac
    }
    toggle() { # visible after it
        "$binary" 2> /dev/null
        until_prints "visible=$1" state > /dev/null
        hook Settle 300 5000 > /dev/null
    }
    toggle 0
    # Back and forth, as a size that stays behind shows only then.
    for screen in 1 2 1 2; do
        use "$screen"
        toggle 1
        share=$([ "$screen" = 1 ] && echo 360 || echo 450)
        check "the window has the size for the screen in use, $screen" "$share" "$(until_prints "$share" tall)"
        # Only where the window is does a double click select a row, on each screen another one.
        before=$(hook Clipboard)
        sleep 0.6
        if [ "$screen" = 1 ]; then
            pointer click 90 180 272 2
        else
            pointer click 1386 260 272 2
        fi
        selected() { copied | grep -E '^7.line[0-9]+$' | grep -vxqF "$before" && echo yes; }
        check "and is on it, $screen" yes "$(until_prints yes selected)"
        toggle 0
    done
    toggle 1
fi

if [ "$desktop" = sway ]; then
    # The screen of the main window, whether it floats, and its place on the screen.
    place() {
        swaymsg -t get_tree | python3 -c '
import json, sys

def walk(node, output):
    if node["type"] == "output":
        output = node
    if (node.get("app_id") or "").startswith("io.github.marcjose.kudari.window."):
        x, y = (node["rect"][side] - output["rect"][side] for side in "xy")
        print(output["name"], node["type"], x, y, "focused" if node["focused"] else "")
    for child in node["nodes"] + node["floating_nodes"]:
        walk(child, output)

walk(json.load(sys.stdin), None)'
    }
    close() {
        "$binary" 2> /dev/null
        until_prints visible=0 state > /dev/null
        until_prints "" place > /dev/null
    }
    close
    for screen in HEADLESS-1 HEADLESS-2; do
        swaymsg -q "focus output $screen"
        "$binary" 2> /dev/null
        spot="$screen floating_con $([ "$screen" = HEADLESS-1 ] && echo 64 || echo 80) 0 focused"
        check "the window opens at the top of the screen in use, $screen" "$spot" "$(until_prints "$spot" place)"
        close
    done
    # Which screen is the first is up to the desktop. Another one has the focus for one of them.
    swaymsg -q "focus output HEADLESS-1"
    opens() { place | grep -E "floating_con (64|80) 0 focused" | cut -d' ' -f1; }
    opened() { [ -n "$(opens)" ] && echo yes; }
    screens=
    for number in 1 2; do
        hook SetSetting Screen "$number"
        "$binary" 2> /dev/null
        until_prints yes opened > /dev/null
        screens="$screens$(opens) "
        close
    done
    check "the window opens on each screen of the settings, with the keyboard" "HEADLESS-1 HEADLESS-2 " \
        "$(printf '%s' "$screens" | tr ' ' '\n' | sort | tr '\n' ' ')"
    "$binary" 2> /dev/null
    until_prints yes opened > /dev/null
    screen=$(opens)
    hook SetSetting Position 0
    spot="$screen floating_con 0 0 focused"
    check "an open window moves to its new place" "$spot" "$(until_prints "$spot" place)"
    close
    swaymsg -q reload
    hook Settle 500 5000 > /dev/null
    "$binary" 2> /dev/null
    check "the window is at its place after Sway forgot the rules" "$spot" "$(until_prints "$spot" place)"
    close
    "$binary" 2> /dev/null
    check "and the next time" "$spot" "$(until_prints "$spot" place)"
fi

quit
check "quitting ends the program" 0 "$?"
check "the QML reports no errors" "" "$(grep -E 'qrc:.*(Error|is not)' "$work/kudari.log")"

# A factor of the user for Qt makes the interface larger, but not the window, which takes 90 % of
# the width in the middle of its screen. Nothing takes a picture of Weston.
if [ "$desktop" != weston ]; then
    printf '[Dialogs]\nFirstRun=false\nConfirmQuit=false\n[Window]\nKeepOpen=true\n' > "$work/config/kudarirc"
    export QT_SCALE_FACTOR=1.5
    start
    show
    # The window is white in the light look. The bar for scrolling is at its right edge.
    spans() {
        grim -t ppm "$work/screen.ppm" && python3 -c '
import sys

_, size, _, pixels = open(sys.argv[1], "rb").read().split(b"\n", 3)
width = int(size.split()[0])
row = pixels[3 * width * 150 : 3 * width * 151]
white = [x for x in range(width) if min(row[3 * x : 3 * x + 3]) > 250]
left, right = (white[0], white[-1] + 1) if white else (0, 0)
start, end = (0, width) if width < 2880 else (0, 1280) if left < 1280 else (1280, 2880)
share = 100 * (right - left) / (end - start)
middle = abs((left - start) - (end - right)) <= 24
print("yes" if middle and 87 < share < 91 else f"no: {left} to {right} of {start} to {end}")' "$work/screen.ppm"
    }
    check "with a factor for Qt, the window keeps its width and its place" yes "$(until_prints yes spans)"
    quit
    unset QT_SCALE_FACTOR
fi

echo "$checks checks, $failures failed"
[ "$failures" -eq 0 ]
