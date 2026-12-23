#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Builds a .deb or .rpm package of a release from its source tarball, inside a container of
# the distribution it is for, as root; .github/workflows/linux-packages.yml calls it.
#
#   tools/linux-package.sh TARBALL OUTDIR
#
# The tarball is that of kudari, or of kudari-cosmic or kudari-gnome, the interfaces for COSMIC and
# GNOME. The distribution comes from /etc/os-release: Debian and Ubuntu get a .deb from
# packaging/debian or the folder there for the interface, Fedora and openSUSE an .rpm from the spec
# in packaging/rpm. The script installs what the build needs and Rust, checks the package with
# lintian or rpmlint, installs it, checks its files as tools/dist.sh verify does and starts the
# installed Kudari; on GNOME, it runs the GUI test with it. The package lands in OUTDIR as
# kudari-X.Y.Z-x86_64-DISTRIBUTION.deb or .rpm.
# Locally, from the unpacked tarball, with xz installed in the container:
#
#   docker run --rm -v "$PWD:/src:ro" -v /tmp/out:/out ubuntu:26.04 sh -c \
#       'apt-get update && apt-get install -y xz-utils && tar -xf /src/kudari-X.Y.Z.tar.xz -C /tmp &&
#        /tmp/kudari-X.Y.Z/tools/linux-package.sh /src/kudari-X.Y.Z.tar.xz /out'
set -eu

die() { echo "linux-package: $*" >&2; exit 1; }
[ $# = 2 ] || die "usage: tools/linux-package.sh TARBALL OUTDIR"
tarball=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
out=$(mkdir -p "$2" && cd "$2" && pwd)
name=$(basename "$tarball" .tar.xz)
case $name in
    kudari-cosmic-*) package=kudari-cosmic recipe=debian-cosmic ;;
    kudari-gnome-*) package=kudari-gnome recipe=debian-gnome ;;
    *) package=kudari recipe=debian ;;
esac
version=${name#"$package"-}
# shellcheck source=/dev/null # the release of the container
. /etc/os-release
case $ID in
    debian) distro=debian$VERSION_ID suffix="~deb$VERSION_ID" ;;
    ubuntu) distro=ubuntu$VERSION_ID suffix="~ubuntu$VERSION_ID" ;;
    fedora) distro=fedora$VERSION_ID ;;
    opensuse-tumbleweed) distro=opensuse-tumbleweed ;;
    *) die "no package for $ID" ;;
esac

# What opens the window of the installed Kudari besides what the package brings: for COSMIC a
# compositor, as it draws on Wayland only, and for GNOME what the GUI test needs, with the portal
# that tells programs whether the user wants it dark.
case $package-$ID in
    kudari-cosmic-*) desktop=sway ;;
    kudari-gnome-fedora)
        desktop="foot ibus python3-gobject at-spi2-core dejavu-sans-mono-fonts mesa-dri-drivers mesa-vulkan-drivers
            xorg-x11-server-Xwayland xdg-desktop-portal-gnome"
        ;;
    kudari-gnome-opensuse*)
        desktop="foot ibus python3-gobject typelib-1_0-Atspi-2_0 at-spi2-core dejavu-fonts Mesa-dri libvulkan_lvp
            xwayland xdg-desktop-portal-gnome"
        ;;
    kudari-gnome-*)
        desktop="foot ibus python3-gi gir1.2-atspi-2.0 at-spi2-core fonts-dejavu-core mesa-vulkan-drivers
            xwayland xdg-desktop-portal-gnome"
        ;;
    *) desktop= ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -x -C "$work" -f "$tarball"
source=$work/$name
# Every file of the tarball carries the time of the last commit.
SOURCE_DATE_EPOCH=$(stat -c %Y "$source/Cargo.toml")
export SOURCE_DATE_EPOCH
# The crates come from the tarball; the build fails rather than download one it lacks.
export CARGO_NET_OFFLINE=true

# The QML modules and the style that Kudari loads at run time, which no library names.
# Debian and Ubuntu name packages; Fedora and openSUSE have capabilities for QML imports.
# The icon theme hicolor is a branding package on openSUSE, which rpmlint does not let a
# package require; the frameworks bring it there.
qml_debian="qml6-module-org-kde-kirigami, qml6-module-org-kde-kirigamiaddons-formcard,
         qml6-module-org-kde-kirigamiaddons-settings, qml6-module-org-kde-kquickcontrols,
         qml6-module-org-kde-desktop,
         qml6-module-qtquick-controls, qml6-module-qtquick-layouts, qml6-module-qtquick-window,
         qt6-wayland, hicolor-icon-theme"
qml_fedora="qt6qml(org.kde.kirigami) qt6qml(org.kde.kirigamiaddons.formcard)
qt6qml(org.kde.kirigamiaddons.settings) qt6qml(org.kde.kquickcontrols)
qt6qml(org.kde.desktop) qt6qml(QtQuick.Controls) qt6qml(QtQuick.Layouts) qt6-qtsvg qt6-qtwayland
hicolor-icon-theme"
qml_suse="qt6qmlimport(org.kde.kirigami) qt6qmlimport(org.kde.kirigamiaddons.formcard)
qt6qmlimport(org.kde.kirigamiaddons.settings) qt6qmlimport(org.kde.kquickcontrols) qt6qmlimport(org.kde.desktop) qt6qmlimport(QtQuick.Controls)
qt6qmlimport(QtQuick.Layouts) qt6-wayland"

# Rust, newer than the distributions bring, from rustup-init of this version with this
# SHA-256, which tools/update-pins.py renews; outside HOME, which debhelper changes.
RustupVersion=1.29.4
RustupSha256=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13
rust() {
    export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH="/opt/cargo/bin:$PATH"
    curl --proto '=https' --tlsv1.2 -sSfo "$work/rustup-init" \
        "https://static.rust-lang.org/rustup/archive/$RustupVersion/x86_64-unknown-linux-gnu/rustup-init"
    echo "$RustupSha256  $work/rustup-init" | sha256sum -c --quiet
    chmod +x "$work/rustup-init"
    "$work/rustup-init" -y -q --no-modify-path --profile minimal --default-toolchain stable
    rustc --version
}

build_deb() {
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    # shellcheck disable=SC2086 # one package a word
    apt-get install -y -qq --no-install-recommends ca-certificates curl dpkg-dev devscripts \
        lintian appstream desktop-file-utils binutils dbus-daemon xz-utils $desktop > /dev/null
    cp -R "$source/packaging/$recipe" "$source/debian"
    deps=$(printf '%s' "$qml_debian" | tr '\n' ' ' | tr -s ' ')
    sed -i "s|@QML_DEPENDS@|$deps|" "$source/debian/control"
    date=$(date -u -R -d "@$SOURCE_DATE_EPOCH")
    cat > "$source/debian/changelog" <<EOF
$package ($version-1$suffix) $VERSION_CODENAME; urgency=medium

  * Kudari $version: https://github.com/MarcJose/kudari/releases/tag/v$version

 -- Marc Jose <marc@hahn-jose.de>  $date
EOF
    apt-get build-dep -y -qq "$source" > /dev/null
    rust
    (cd "$source" && dpkg-buildpackage -b -us -uc)
    result=$out/$name-x86_64-$distro.deb
    cp "$work/$package"_*.deb "$result"
    lintian --fail-on error,warning "$result"
    apt-get install -y -qq "$result" > /dev/null
    dpkg-deb -x "$result" "$work/root"
}

build_rpm() {
    if [ "$ID" = fedora ]; then
        install="dnf -y -q --setopt=install_weak_deps=False install"
        appstream=appstream dbus=dbus-daemon
    else
        # Tumbleweed rolls on: the image can be a day ahead of its mirror, and zypper then
        # asks how to resolve; it is to pick the versions the mirror has.
        install="zypper --non-interactive --quiet install --no-recommends --force-resolution"
        appstream=AppStream dbus=dbus-1-daemon
    fi
    # rpm comes along with rpm-build, so that both are of one build: a newer rpm-build from the
    # mirror of Tumbleweed, built for a newer Lua, beside the rpm of the image made rpmspec
    # panic ("version mismatch: app. needs 504.0, Lua core provides 505.0").
    # shellcheck disable=SC2086 # one package a word
    $install curl rpm rpm-build rpmlint $appstream $dbus desktop-file-utils binutils cpio xz tar $desktop > /dev/null
    if [ "$ID" = fedora ]; then qml=$qml_fedora; else qml=$qml_suse; fi
    spec=$work/$package.spec
    # shellcheck disable=SC2086 # one package a word
    requires=$(printf '%s\n' $qml | sed 's/^/Requires:       /')
    awk -v r="$requires" '$0 == "@QML_REQUIRES@" { print r; next } { print }' \
        "$source/packaging/rpm/$package.spec" > "$spec"
    cat >> "$spec" <<EOF

%changelog
* $(LC_ALL=C date -u -d "@$SOURCE_DATE_EPOCH" '+%a %b %d %Y') Marc Jose <marc@hahn-jose.de> - $version-1
- Kudari $version: https://github.com/MarcJose/kudari/releases/tag/v$version
EOF
    # shellcheck disable=SC2046 # one capability a line
    $install $(rpmspec -q --buildrequires --define "version $version" "$spec") > /dev/null
    rust
    top=$work/rpmbuild
    mkdir -p "$top/SOURCES"
    cp "$tarball" "$top/SOURCES/"
    rpmbuild -bb --define "_topdir $top" --define "version $version" \
        --define "use_source_date_epoch_as_buildtime 1" --define "clamp_mtime_to_source_date_epoch 1" "$spec"
    result=$out/$name-x86_64-$distro.rpm
    cp "$top/RPMS/x86_64/$package"-[0-9]*.rpm "$result"
    rpmlint -c "$source/packaging/rpm/rpmlint.toml" "$result"
    # zypper installs a package that no key signed only when told so.
    if [ "$ID" = fedora ]; then $install "$result"; else $install --allow-unsigned-rpm "$result"; fi > /dev/null
    mkdir "$work/root"
    (cd "$work/root" && rpm2cpio "$result" | cpio -idm --quiet)
}

case $ID in
    debian | ubuntu) build_deb ;;
    *) build_rpm ;;
esac
# The checks of tools/dist.sh on the files of the package, and that the program starts with
# the libraries that installing the package brought. Not on the installed files: the images
# of the distributions leave out manual pages and documentation.
"$source/tools/dist.sh" verify "$work/root"

mkdir -m 700 "$work/run"
export XDG_RUNTIME_DIR="$work/run"

# The interface for COSMIC loads libraries as it opens its window, where one that is missing
# shows. Sway without a screen is enough of a desktop for that. The window is there once it has a
# picture, which the protocol tells: not every version of Sway lists such a window.
if [ "$package" = kudari-cosmic ]; then
    cat > "$work/watch" <<EOF
until surface=\$(sed -n 's/.*get_layer_surface(.*\(wl_surface[@#][0-9]*\).*/\1/p' "$work/start.log" | head -n 1)
    [ -n "\$surface" ] && grep -q "\$surface\.attach(wl_buffer" "$work/start.log"; do
    sleep 1
done
# Before the desktop goes, which no program survives.
grep -E 'panicked|panic in thread' "$work/start.log" || echo open > "$work/window"
swaymsg exit
EOF
    cat > "$work/sway" <<EOF
exec "WAYLAND_DEBUG=client timeout 60 kudari-cosmic open > '$work/start.log' 2>&1; swaymsg exit"
exec "sh '$work/watch'"
EOF
    # Fedora gives sway the capability to raise its priority, and a container without that
    # capability may not start such a program at all. A copy comes without it.
    cp "$(command -v sway)" "$work/sway-program"
    WLR_BACKENDS=headless WLR_RENDERER=pixman dbus-run-session -- "$work/sway-program" -c "$work/sway" \
        > "$work/sway.log" 2>&1 || true
    if [ ! -s "$work/window" ]; then
        cat "$work/sway.log" || true
        tail -n 100 "$work/start.log" || true
        die "the installed Kudari did not open its window"
    fi
    echo "$result"
    exit 0
fi

# GNOME Shell runs the extension of the package, which knows only some versions of it. The GUI test
# uses both with the installed program.
if [ "$package" = kudari-gnome ]; then
    python3 "$source/tests/gui/gnome.py" /usr/bin/kudari-gnome || die "the installed Kudari fails its GUI test"
    echo "$result"
    exit 0
fi

# The installed program loads its QML at the start, where a module that is missing or too
# old shows. Without a compositor it runs on the platform offscreen, with a session bus of
# its own, and is to be still running after ten seconds.
status=0
QT_QPA_PLATFORM=offscreen timeout 10 dbus-run-session -- kudari \
    > "$work/start.log" 2>&1 || status=$?
if [ "$status" != 124 ] || grep -E 'failed to load component|is not installed|non-existent property|is not a type|unavailable' "$work/start.log"; then
    cat "$work/start.log"
    die "the installed Kudari did not start (status $status)"
fi
echo "$result"
