#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Installs the interface for COSMIC, which Cargo built; the packages of every distribution use it.
#
#   tools/install-cosmic.sh PROGRAM [PREFIX]
#
# PREFIX is /usr/local without one. As with make, DESTDIR names the folder that stands for the
# root of the system while a package is made.
set -eu

[ $# = 1 ] || [ $# = 2 ] || { echo "usage: tools/install-cosmic.sh PROGRAM [PREFIX]" >&2; exit 1; }
program=$1
prefix=${2:-/usr/local}
root=$(cd "$(dirname "$0")/.." && pwd)
to=${DESTDIR:-}$prefix
id=io.github.marcjose.kudari

file() { install -D -m 644 "$root/$1" "$to/$2"; }

install -D -m 755 "$program" "$to/bin/kudari-cosmic"
file "data/$id.cosmic.desktop" "share/applications/$id.cosmic.desktop"
# The full path starts the program from folders outside of PATH too.
sed -i "s|^Exec=|Exec=$prefix/bin/|" "$to/share/applications/$id.cosmic.desktop"
file "data/$id.cosmic.metainfo.xml" "share/metainfo/$id.cosmic.metainfo.xml"
# The icons of Kudari under names of their own, so that both interfaces can be installed.
file "data/icons/$id.svg" "share/icons/hicolor/scalable/apps/$id.cosmic.svg"
file "data/icons/$id-symbolic.svg" "share/icons/hicolor/scalable/apps/$id.cosmic-symbolic.svg"
file docs/kudari-cosmic.1 share/man/man1/kudari-cosmic.1
file LICENSES/MIT.txt share/doc/kudari-cosmic/MIT.txt
file THIRD_PARTY_LICENSES-cosmic share/doc/kudari-cosmic/THIRD_PARTY_LICENSES
