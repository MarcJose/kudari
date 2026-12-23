#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Installs an interface that is a program of its own, which Cargo built; the packages of every
# distribution use it.
#
#   tools/install-interface.sh cosmic|gnome PROGRAM [PREFIX]
#
# PREFIX is /usr/local without one. As with make, DESTDIR names the folder that stands for the
# root of the system while a package is made.
set -eu

usage() { echo "usage: tools/install-interface.sh cosmic|gnome PROGRAM [PREFIX]" >&2; exit 1; }
[ $# = 2 ] || [ $# = 3 ] || usage
case $1 in cosmic | gnome) ;; *) usage ;; esac
interface=$1
program=$2
prefix=${3:-/usr/local}
root=$(cd "$(dirname "$0")/.." && pwd)
to=${DESTDIR:-}$prefix
name=kudari-$interface
icon=io.github.marcjose.kudari
id=$icon.$interface

file() { install -D -m 644 "$root/$1" "$to/$2"; }

install -D -m 755 "$program" "$to/bin/$name"
file "data/$id.desktop" "share/applications/$id.desktop"
# The full path starts the program from folders outside of PATH too.
sed -i "s|^Exec=|Exec=$prefix/bin/|" "$to/share/applications/$id.desktop"
file "data/$id.metainfo.xml" "share/metainfo/$id.metainfo.xml"
# The icons of Kudari under names of their own, so that all interfaces can be installed.
file "data/icons/$icon.svg" "share/icons/hicolor/scalable/apps/$id.svg"
file "data/icons/$icon-symbolic.svg" "share/icons/hicolor/scalable/apps/$id-symbolic.svg"
file "docs/$name.1" "share/man/man1/$name.1"
file LICENSES/MIT.txt "share/doc/$name/MIT.txt"
file "THIRD_PARTY_LICENSES-$interface" "share/doc/$name/THIRD_PARTY_LICENSES"

if [ "$interface" = gnome ]; then
    # The extension that places the window. GNOME Shell reads its settings from beside it.
    extension=share/gnome-shell/extensions/kudari@marcjose.github.io
    schema=schemas/org.gnome.shell.extensions.kudari.gschema.xml
    for part in extension.js metadata.json "$schema"; do
        file "crates/gnome/extension/$part" "$extension/$part"
    done
    glib-compile-schemas --strict "$to/$extension/schemas"
fi
