#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Builds tests/gui/input.c for the desktops with the virtual devices of wlroots.
#
#   tests/gui/build-input.sh PROGRAM
#
# Needs wayland-scanner, a C compiler, libxkbcommon and the protocols of wlroots.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for protocol in virtual-pointer:/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml \
    virtual-keyboard:"$here/virtual-keyboard-unstable-v1.xml"; do
    wayland-scanner client-header "${protocol#*:}" "$work/${protocol%%:*}-client.h"
    wayland-scanner private-code "${protocol#*:}" "$work/${protocol%%:*}-code.c"
done
cc -O1 -I"$work" "$here/input.c" "$here/input_wlroots.c" "$work"/*-code.c -lwayland-client -lxkbcommon -lm -o "$1"
