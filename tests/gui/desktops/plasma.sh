# shellcheck shell=sh
# What run.sh sets and reads.
# shellcheck disable=SC2034,SC2154
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Plasma for tests/gui/run.sh: a virtual KWin. Each desktop has a file with these functions:
#
#   desktop_prepare              builds the program `$work/input` and what the desktop needs
#   desktop_start SCREENS LOG    starts the desktop with screens of 1280x800 pixels, waits for
#                                it, and sets WAYLAND_DISPLAY and `desktop_pid`; fails if it
#                                does not start
#   desktop_stop                 ends it
#   desktop_origin TITLE         prints where the window with this title is, as "LEFT TOP"
#                                without its frame; the main window if none has it
#   desktop_window               prints how the main window stands, which is `desktop_above` kept
#                                above the others and `desktop_covered` otherwise
#   desktop_look dark|light      gives the desktop that look
#   desktop_drop_screen          takes the last screen away, after which the state of the main
#                                window, open before, is `desktop_dropped`

desktop_prepare() {
    wayland-scanner client-header "$here/fake-input.xml" "$work/fake-input-client.h" \
        && wayland-scanner private-code "$here/fake-input.xml" "$work/fake-input-code.c" \
        && cc -O1 -I"$work" "$here/input.c" "$here/input_kwin.c" "$work/fake-input-code.c" -lwayland-client -lm -o "$work/input" \
        || return
    # KWin allows its fake input to a program that a desktop file names.
    cat > "$work/data/applications/kudari-gui-test.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Kudari GUI test
Exec=$work/input
NoDisplay=true
X-KDE-Wayland-Interfaces=org_kde_kwin_fake_input
DESKTOP
    kbuildsycoca6 > /dev/null 2>&1
}

# KWin needs a render device; where there is no GPU, such as in the CI, the kernel module
# vgem provides one, on which Mesa draws in software.
desktop_start() { # screens, log
    export WAYLAND_DISPLAY=kudari-gui-test
    desktop_log=$2
    kwin_wayland --virtual --no-lockscreen --socket="$WAYLAND_DISPLAY" --output-count "$1" --width 1280 --height 800 > "$2" 2>&1 &
    desktop_pid=$!
    tries=0
    until kwin_answers; do
        tries=$((tries + 1))
        [ "$tries" -le 100 ] && kill -0 "$desktop_pid" 2>/dev/null || return 1
        sleep 0.1
    done
}
kwin_answers() {
    [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && qdbus6 org.kde.KWin /Scripting > /dev/null 2>&1
}

desktop_stop() {
    kill "$desktop_pid" 2>/dev/null
    wait "$desktop_pid" 2>/dev/null
}

# Asks KWin about each window of Kudari, `w`, and prints what the script gives to tell(). The
# answers come in the log of KWin, each with the mark of its question.
kwin_ask() { # script
    kwin_mark=kudari-$(date +%s%N)
    cat > "$work/ask.js" <<EOF
const tell = text => console.warn("$kwin_mark " + text);
for (const w of workspace.stackingOrder) {
    if (w.pid == $kudari && !w.deleted) {
        $1
    }
}
tell("end");
EOF
    kwin_script=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$work/ask.js" "$kwin_mark")
    qdbus6 org.kde.KWin "/Scripting/Script$kwin_script" org.kde.kwin.Script.run
    tries=0
    until grep -q "$kwin_mark end" "$desktop_log" || [ "$tries" -gt 250 ]; do tries=$((tries + 1)); sleep 0.02; done
    qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$kwin_mark" > /dev/null
    sed -n "/$kwin_mark end/d; s/.*$kwin_mark //p" "$desktop_log"
}

# The main window has no title as a surface of the layer shell.
desktop_origin() { # title
    kwin_ask 'tell(Math.round(w.clientGeometry.x) + " " + Math.round(w.clientGeometry.y) + " " + w.caption);' \
        | awk -v title="$1" '{ at = $1 " " $2; sub(/^[^ ]+ [^ ]+ ?/, "") } $0 == title { found = at } $0 == "" { main = at }
            END { print found != "" ? found : main }'
}

# The layer of the main window, "normal" where other windows can cover it and "above" over them,
# where it is, whether it stays above, and whether it is out of the task bar and the switcher.
# 64 is the left edge of a window of 90 % in the middle of 1280 pixels.
desktop_above="above 64,0"
desktop_covered="normal 64,0 false true true"
desktop_window() {
    # A window that just closed stays a moment for its animation. KWin has the other three only of
    # normal windows.
    kwin_ask 'if (w.frameGeometry.width > 640) {
        const layer = {2: "normal", 3: "above"}[w.layer] ?? "layer" + w.layer;
        const kind = layer == "above" ? "" : " " + w.keepAbove + " " + w.skipTaskbar + " " + w.skipSwitcher;
        tell(layer + " " + w.frameGeometry.x + "," + w.frameGeometry.y + kind);
    }' | sort -u
}

desktop_look() { # dark or light
    case $1 in
    dark) cp /usr/share/color-schemes/BreezeDark.colors "$XDG_CONFIG_HOME/kdeglobals" ;;
    light) cp /usr/share/color-schemes/BreezeLight.colors "$XDG_CONFIG_HOME/kdeglobals" ;;
    esac
    kwriteconfig6 --notify --file kdeglobals --group General --key KudariTest "$1"
}

# KWin closes the window of a screen that goes away.
desktop_dropped=visible=0
desktop_drop_screen() {
    kwin_output=$(kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '/^Output:/ { name = $3 } END { print name }')
    kscreen-doctor "output.$kwin_output.disable" > /dev/null 2>&1
}
