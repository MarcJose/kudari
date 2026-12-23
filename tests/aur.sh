#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Builds a package for the AUR as an AUR helper would, installs it and starts the program;
# the CI runs it as root in an Arch container:
#
#   tests/aur.sh git    kudari-git, from the commit checked out here
#   tests/aur.sh bin    kudari-bin, from the release that its PKGBUILD names
#
# and the same for the interfaces for COSMIC and GNOME with cosmic-git, cosmic-bin, gnome-git and
# gnome-bin.
#
# makepkg does not run as root, so a user of its own builds. With SRCDEST set, makepkg takes
# downloads from there, such as a package of a release that is not published yet. Without it,
# a package of a release is skipped while GitHub does not know its release, which happens between a new
# first release and the update of the PKGBUILD by tools/aur.py.
set -eu
die() { echo "aur: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "needs root, to install the dependencies and the package"
case ${1:-} in
    git | bin) program=kudari ;;
    cosmic-git | cosmic-bin | gnome-git | gnome-bin) program=kudari-${1%-*} ;;
    *) die "usage: tests/aur.sh [cosmic-|gnome-]git|bin" ;;
esac
name=kudari-$1
kind=${1##*-}

root=$(cd "$(dirname "$0")/.." && pwd)
if [ "$kind" = bin ] && [ -z "${SRCDEST:-}" ]; then
    source=$(sed -n 's/^\tsource_x86_64 = //p' "$root/packaging/aur/$name/.SRCINFO")
    status=$(curl --silent --head --location --output /dev/null --write-out '%{http_code}' "$source")
    if [ "$status" = 404 ]; then
        echo "::notice::$name skipped: $source is not published (yet)"
        exit 0
    fi
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
id builder > /dev/null 2>&1 || useradd --create-home builder
cp "$root/packaging/aur/$name/PKGBUILD" "$work/"
if [ "$kind" = git ]; then
    # This commit instead of main on GitHub; makepkg clones it as the user who builds. In the
    # CI, the checkout belongs to another user than root, which git distrusts without the
    # safe.directory.
    commit=$(git -c safe.directory="$root" -C "$root" rev-parse HEAD)
    sed -i "s|^source=(\"git+\$url.git\")|source=(\"kudari::git+file://$root#commit=$commit\")|" "$work/PKGBUILD"
    grep -q "^source=(\"kudari::git+file://$root#commit=$commit\")" "$work/PKGBUILD" ||
        die "the source of $name did not change"
    runuser -u builder -- git config --global --add safe.directory "$root"
fi
chmod -R a+rwX "$work"

# What makepkg --syncdeps would install, without the sudo that it needs for that.
# shellcheck disable=SC2046 # the list of packages is meant to split
pacman -S --noconfirm --needed $(sed -n 's/^\t\(make\)\?depends = //p' "$root/packaging/aur/$name/.SRCINFO")
if [ "$kind" = git ]; then
    # With a Rust too old, such as a toolchain that rustup has not updated, it stops before
    # the build and says what to do.
    mkdir -m 755 "$work/old"
    printf '#!/bin/sh\necho "rustc 1.0.0 (a-test 2015-05-15)"\n' > "$work/old/rustc"
    chmod 755 "$work/old/rustc"
    if said=$(cd "$work" && runuser -u builder -- env PATH="$work/old:$PATH" makepkg --noconfirm --nobuild 2>&1); then
        die "$name takes a Rust too old"
    fi
    case $said in
        *"rustup update stable"*) ;;
        *) die "$name does not say how to update Rust: $said" ;;
    esac
fi
(cd "$work" && runuser -u builder -- env ${SRCDEST:+SRCDEST="$SRCDEST"} makepkg --noconfirm)
package=$(find "$work" -maxdepth 1 -name "$name-[0-9]*.pkg.tar.zst" | head -1)
[ -n "$package" ] || die "makepkg made no package"
# The program has no debug information to split off, so there is no package of it.
if find "$work" -maxdepth 1 -name "$name-debug-*.pkg.tar.zst" | grep -q .; then
    die "makepkg made a package of debug information for $name, which is empty"
fi

# Warnings stay: namcap cannot see what Kudari loads through QML and plugins.
findings=$(namcap "$package")
echo "$findings"
if echo "$findings" | grep -q ' E: '; then
    die "namcap found errors in $name"
fi
pacman -U --noconfirm "$package"
QT_QPA_PLATFORM=offscreen "$program" --version
# The images of Arch Linux leave out /usr/share/doc, so a link to a license there is broken.
for license in LICENSE THIRD_PARTY_LICENSES; do
    [ -s "/usr/share/licenses/$name/$license" ] || die "$name has no license file $license"
done
pacman -R --noconfirm "$name"
