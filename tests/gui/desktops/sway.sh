# shellcheck shell=sh
# What run.sh sets and reads.
# shellcheck disable=SC2034,SC2154
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Sway for tests/gui/run.sh, without a screen. plasma.sh tells what each function does.

desktop_prepare() {
    "$here/build-input.sh" "$work/input"
}

desktop_start() { # screens, log
    desktop_log=$2
    mkdir -p "$XDG_CONFIG_HOME/sway"
    rm -f "$work/sway-session"
    # Sway tells its own programs where it listens.
    cat > "$XDG_CONFIG_HOME/sway/config" <<EOF
output HEADLESS-1 mode --custom 1280x800 position 0 0
output HEADLESS-2 mode --custom 1280x800 position 1280 0
exec echo "\$WAYLAND_DISPLAY \$SWAYSOCK" > "$work/sway-session"
EOF
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=$1 sway > "$2" 2>&1 &
    desktop_pid=$!
    tries=0
    until [ -s "$work/sway-session" ]; do
        tries=$((tries + 1))
        [ "$tries" -le 100 ] && kill -0 "$desktop_pid" 2>/dev/null || return 1
        sleep 0.1
    done
    read -r WAYLAND_DISPLAY SWAYSOCK < "$work/sway-session"
    KUDARI_INPUT_AREA=$(($1 * 1280))x800
    export WAYLAND_DISPLAY SWAYSOCK KUDARI_INPUT_AREA
    # For the services that the bus starts, such as the portals.
    dbus-update-activation-environment WAYLAND_DISPLAY XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR HOME
    # Without a keyboard and a mouse, nobody gets the focus and the pointer: these stay.
    "$work/input" stay 640 700 > /dev/null 2>&1 &
    sway_devices=$!
}

desktop_stop() {
    kill "$sway_devices" "$desktop_pid" 2>/dev/null
    wait "$sway_devices" "$desktop_pid" 2>/dev/null
}

# The main window has an id of its own there, as the rules of Sway for its place go by that.
# Prints for each window of Kudari its kind, its place, whether it is the main one and its title.
sway_windows() {
    swaymsg -r -t get_tree | python3 -c '
import json, sys

def walk(node):
    app = node.get("app_id") or ""
    if app.startswith("io.github.marcjose.kudari"):
        at, inner = node["rect"], node["window_rect"]
        main = "main" if ".window." in app else "other"
        print(node["type"], at["x"] + inner["x"], at["y"] + inner["y"], main, node["name"])
    for child in node["nodes"] + node["floating_nodes"]:
        walk(child)

walk(json.load(sys.stdin))'
}

desktop_origin() { # title
    sway_windows | awk -v title="$1" '{ at = $2 " " $3; main = $4 == "main"; sub(/^([^ ]+ ){4}/, "") }
        main { window = at } !main && $0 == title { found = at } END { print found != "" ? found : window }'
}

# It floats over the others in any case.
desktop_above="floating_con 64,0"
desktop_covered=$desktop_above
desktop_window() { sway_windows | awk '$4 == "main" { print $1 " " $2 "," $3 }'; }

# By the portal, which tells what the user chose in the settings.
desktop_look() { gsettings set org.gnome.desktop.interface color-scheme "prefer-$1"; } # dark or light

# The window moves to the screen that is left.
desktop_dropped=visible=1
desktop_drop_screen() { swaymsg -q output HEADLESS-2 disable; }
