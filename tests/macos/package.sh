#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT

# Checks the packages that tools/macos_package.py made in DIRECTORY, and unpacks Kudari.app to
# FOLDER, where the GUI test can use it.
#
#     tests/macos/package.sh DIRECTORY FOLDER
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
out=$1 folder=$2
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/macos/Cargo.toml" | head -1)
name="kudari-$version-aarch64-macos"
mount=$(mktemp -d)
trap 'hdiutil detach -quiet "$mount" 2> /dev/null || true; rmdir "$mount"' EXIT

fail() {
    echo "$*" >&2
    exit 1
}

value() {
    plutil -extract "$1" raw "$2"
}

check() {
    local app=$1
    codesign --verify --deep --strict "$app"
    [ "$(value CFBundleIdentifier "$app/Contents/Info.plist")" = io.github.marcjose.kudari ] || fail "another identifier"
    [ "$(value CFBundleShortVersionString "$app/Contents/Info.plist")" = "${version%%-*}" ] || fail "another version"
    [ "$("$app/Contents/MacOS/kudari" --version)" = "kudari-macos $version" ] || fail "the program tells another version"
    # Kudari brings no library along, so it can only need those of macOS.
    if otool -L "$app/Contents/MacOS/kudari" | tail -n +2 | grep -vE '^\s+(/System/Library|/usr/lib)/'; then
        fail "a library that macOS does not have"
    fi
    [ "$(vtool -show-build "$app/Contents/MacOS/kudari" | awk '$1 == "minos" { print $2 }')" = 15.0 ] || fail "another oldest macOS"
    iconutil --convert iconset --output "$folder/icons.iconset" "$app/Contents/Resources/Kudari.icns"
    rm -r "$folder/icons.iconset"
    for catalogue in "$root"/po/*/kudari.po; do
        language=$(basename "$(dirname "$catalogue")")
        plutil -lint -s "$app/Contents/Resources/${language/_/-}.lproj/InfoPlist.strings"
    done
}

mkdir -p "$folder"
ditto -x -k "$out/$name.zip" "$folder"
check "$folder/Kudari.app"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mount" "$out/$name.dmg"
check "$mount/Kudari.app"
[ "$(readlink "$mount/Applications")" = /Applications ] || fail "nothing to drag Kudari onto"
echo "The packages are fine."
