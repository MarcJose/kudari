#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Makes the files of a release; .github/workflows/release.yml calls it.
#
#   tools/dist.sh source OUTDIR [PACKAGE]  source tarball with all crates, and its SBOMs
#   tools/dist.sh binary TARBALL OUTDIR    package for x86_64, built from that tarball
#   tools/dist.sh verify DIR               check an installed tree, such as a package
#   tools/dist.sh vendor DIR [PACKAGE]     put the crates into DIR, as the tarball has them
#
# PACKAGE is kudari, the interface with Qt, or kudari-cosmic or kudari-gnome, those for COSMIC
# and GNOME. Each has a tarball with the crates that it builds from; without PACKAGE it is kudari.
#
# Both archives are reproducible: their contents get the time of the last commit, and the
# build leaves out the directories it ran in. Building the same tarball twice, anywhere,
# gives the same package; the release workflow does exactly that before publishing.
set -eu

die() { echo "dist: $*" >&2; exit 1; }

# A tar archive that depends on nothing but the files and SOURCE_DATE_EPOCH, not on the
# umask either: directories and programs get 755, other files 644.
archive() { # directory to pack, its parent, output file
    tar --sort=name --format=pax --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
        --mode=u+rwX,go+rX,go-w --pax-option=exthdr.name=%d/PaxHeaders/%f,delete=atime,delete=ctime \
        -C "$2" -cf - "$1" | xz -9 --threads=1 > "$3"
}

# The workspace of a package, below the root.
workspace() {
    case $1 in
        kudari) echo . ;;
        kudari-cosmic | kudari-gnome) echo "crates/${1#kudari-}" ;;
        *) die "no package $1" ;;
    esac
}

source_tarball() {
    package=$2
    workspace=$(workspace "$package")
    out=$(mkdir -p "$1" && cd "$1" && pwd)
    cd "$(dirname "$0")/.."
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
    name=$package-$version
    SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
    export SOURCE_DATE_EPOCH
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT

    git archive --prefix="$name/" HEAD | tar -x -C "$work"
    vendor "$work/$name" "$package"
    archive "$name" "$work" "$out/$name.tar.xz"

    (cd "$work/$name/$workspace" && cargo cyclonedx --format json --spec-version 1.5 --target x86_64-unknown-linux-gnu \
        --override-filename "$name.cdx" > /dev/null && mv "$name.cdx.json" "$out/")
    # The crates as Cargo.lock names them; inside vendor/, syft would also count the lock and
    # test files of the crates themselves.
    SYFT_FILE_METADATA_SELECTION=none syft scan --quiet "dir:$work/$name/$workspace" --exclude ./vendor \
        --source-name "$package" --source-version "$version" \
        -o "spdx-json=$out/$name.spdx.json"
    echo "$out/$name.tar.xz"
}

# The crates go along, so the tarball builds without network: Cargo takes them from vendor/
# as .cargo/config.toml says. cargo vendor prints that configuration on its standard output,
# and not at all with --quiet.
vendor() {
    crates=$1/$(workspace "$2")
    mkdir -p "$crates/.cargo"
    (cd "$crates" && cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml)
    grep -q '^directory = "vendor"$' "$crates/.cargo/config.toml" || die "cargo vendor wrote no configuration"
}

binary_package() {
    tarball=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
    out=$(mkdir -p "$2" && cd "$2" && pwd)
    name=$(basename "$tarball" .tar.xz)
    # An interface that is a program of its own, or none.
    case $name in
        kudari-cosmic-*) interface=cosmic ;;
        kudari-gnome-*) interface=gnome ;;
        *) interface= ;;
    esac
    case $interface in
        # Cargo names a crate outside the workspace by its whole path, and the order of the code
        # in the program goes by these names. So such a one always builds in the same place.
        ?*)
            work=/tmp/$name-build
            mkdir -m 700 "$work" || die "$work is left from another build, or one still runs"
            ;;
        *) work=$(mktemp -d) ;;
    esac
    trap 'rm -rf "$work"' EXIT

    tar -x -C "$work" -f "$tarball"
    source=$work/$name
    # Every file of the tarball carries the time of the last commit.
    SOURCE_DATE_EPOCH=$(stat -c %Y "$source/Cargo.toml")
    export SOURCE_DATE_EPOCH
    # Where it was built must not end up in the program; the compilers would write the paths
    # in. Qt's resource compiler takes its times from SOURCE_DATE_EPOCH (see third_party/).
    export RUSTFLAGS="--remap-path-prefix=$source=/build/$name --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
    # The C++ parts hardened as Arch builds its packages, kudari-git among them: checked
    # buffers and containers, and no stack that grows past its guard page.
    hardening="-Wp,-D_FORTIFY_SOURCE=3 -fstack-clash-protection"
    export CFLAGS="-ffile-prefix-map=$source=/build/$name $hardening"
    export CXXFLAGS="$CFLAGS -Wp,-D_GLIBCXX_ASSERTIONS"
    # The build fails rather than download a crate that the tarball lacks.
    export CARGO_NET_OFFLINE=true

    case $interface in
        ?*)
            (cd "$source/crates/$interface" && CARGO_TARGET_DIR=target cargo build --release --locked)
            DESTDIR="$work/package" "$source/tools/install-interface.sh" "$interface" \
                "$source/crates/$interface/target/release/kudari-$interface" /usr
            "$0" verify "$work/package"
            ;;
        *)
            cmake -S "$source" -B "$source/build" -DCMAKE_INSTALL_PREFIX=/usr > /dev/null
            cmake --build "$source/build"
            DESTDIR="$work/package" cmake --install "$source/build" > /dev/null
            "$0" verify "$work/package"
            # The flags arrived: checked functions of glibc and the checks of the containers of C++.
            for symbol in ' __[a-z]*_chk@' ' _ZSt21__glibcxx_assert_fail'; do
                nm -D --undefined-only "$work/package/usr/bin/kudari" | grep -q -- "$symbol" ||
                    die "bin/kudari was built without the hardening of its C++ parts ($symbol)"
            done
            ;;
    esac
    archive usr "$work/package" "$out/$name-x86_64-linux.tar.xz"
    echo "$out/$name-x86_64-linux.tar.xz"
}

# What an installation must contain, and that the program starts.
verify() {
    cd "$1/usr" || die "$1 holds no usr directory"
    interface=$(find bin -name 'kudari-*' | sed -n 's|^bin/kudari-||p')
    if [ -n "$interface" ]; then
        program=kudari-$interface id=io.github.marcjose.kudari.$interface
        # The translations are in the program.
        own=share/icons/hicolor/scalable/apps/$id-symbolic.svg
        if [ "$interface" = gnome ]; then
            extension=share/gnome-shell/extensions/kudari@marcjose.github.io
            own="$own $extension/extension.js $extension/metadata.json $extension/schemas/gschemas.compiled"
        fi
    else
        program=kudari id=io.github.marcjose.kudari
        own="share/locale/de/LC_MESSAGES/kudari.mo share/dbus-1/services/$id.service
            share/knotifications6/kudari.notifyrc"
    fi
    appstreamcli validate --no-net --pedantic "share/metainfo/$id.metainfo.xml"
    desktop-file-validate "share/applications/$id.desktop"
    # shellcheck disable=SC2086 # one file a word
    for file in "bin/$program" "share/man/man1/$program.1" "share/icons/hicolor/scalable/apps/$id.svg" $own \
        "share/doc/$program/MIT.txt" "share/doc/$program/THIRD_PARTY_LICENSES"; do
        # Packages of distributions compress the manual page and long documents.
        present=
        for candidate in "$file" "$file.gz" "$file.xz" "$file.zst" "$file.bz2"; do
            [ -s "$candidate" ] && present=yes
        done
        [ -n "$present" ] || die "missing from the installation: $file"
    done
    # A package is never a build that counts (the feature stats, which follows keys) or that
    # takes the commands of the GUI test over D-Bus (test-hooks).
    if grep -aq -e 'kudari-stats' -e 'io.github.marcjose.kudari.Test' "bin/$program"; then
        die "bin/$program is a build with the feature stats or test-hooks"
    fi
    # Nor one with the debug service of QML (qml-profile), whose client could run code in it.
    if nm -D --undefined-only "bin/$program" | grep -q QQmlDebuggingEnabler; then
        die "bin/$program is a build with the feature qml-profile"
    fi
    # Its relative relocations come packed, and it stays hardened as before: all symbols
    # bound at the start, then made read-only.
    dynamic=$(readelf -d "bin/$program")
    for entry in '(RELR)' '(FLAGS) *BIND_NOW'; do
        printf '%s\n' "$dynamic" | grep -q -- "$entry" || die "bin/$program lacks $entry"
    done
    readelf -l "bin/$program" | grep -q GNU_RELRO || die "bin/$program has no read-only relocations"
    QT_QPA_PLATFORM=offscreen "bin/$program" --version
}

case ${1:-} in
    source) [ $# = 2 ] || [ $# = 3 ] || die "usage: tools/dist.sh source OUTDIR [PACKAGE]"; source_tarball "$2" "${3:-kudari}" ;;
    binary) [ $# = 3 ] || die "usage: tools/dist.sh binary TARBALL OUTDIR"; binary_package "$2" "$3" ;;
    verify) [ $# = 2 ] || die "usage: tools/dist.sh verify DIR"; verify "$2" ;;
    vendor) [ $# = 2 ] || [ $# = 3 ] || die "usage: tools/dist.sh vendor DIR [PACKAGE]"; vendor "$2" "${3:-kudari}" ;;
    *) die "usage: tools/dist.sh source|binary|verify|vendor ..." ;;
esac
