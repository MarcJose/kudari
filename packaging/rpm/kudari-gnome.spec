# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: CC0-1.0
#
# One spec for Fedora and openSUSE. tools/linux-package.sh builds it from the source tarball of a
# release, with the version from --define "version X.Y.Z"; Rust comes from rustup, the crates
# from the tarball.

Name:           kudari-gnome
Version:        %{version}
Release:        1%{?dist}
Summary:        Drop-down terminal for the GNOME desktop
License:        MIT AND Apache-2.0
URL:            https://github.com/MarcJose/kudari
Source0:        %{url}/releases/download/v%{version}/kudari-gnome-%{version}.tar.xz
ExclusiveArch:  x86_64

# Cargo builds the program as Cargo.toml says, with symbols already stripped: there is
# nothing for a package of debug symbols.
%global debug_package %{nil}
%global extension %{_datadir}/gnome-shell/extensions/kudari@marcjose.github.io

BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4)
BuildRequires:  pkgconfig(libadwaita-1)
# For glib-compile-schemas.
%if 0%{?fedora}
BuildRequires:  glib2
%else
BuildRequires:  glib2-tools
%endif

# The extension for GNOME Shell knows the versions from 50 on.
Requires:       gnome-shell >= 50
# A branding package on openSUSE, which rpmlint does not let a package require.
%if 0%{?fedora}
Requires:       hicolor-icon-theme
%endif

%description
Kudari slides down from the top of the screen at the press of a key. It is a
rewrite of Yakuake in Rust, with tabs, split terminals, and the controls and
colors of GNOME. An extension for GNOME Shell, which places the window and takes
the key, comes along.

%prep
%autosetup -p1

%build
cd crates/gnome
CARGO_TARGET_DIR=target cargo build --release --locked

%install
DESTDIR=%{buildroot} tools/install-interface.sh gnome crates/gnome/target/release/kudari-gnome %{_prefix}

# The licenses are in the folder of the documentation, where tools/dist.sh verify expects them;
# they are marked as licenses there rather than copied.
%files
# openSUSE's %%{_docdir} is /usr/share/doc/packages.
%dir %{_datadir}/doc/kudari-gnome
%license %{_datadir}/doc/kudari-gnome/MIT.txt
%license %{_datadir}/doc/kudari-gnome/THIRD_PARTY_LICENSES
%{_bindir}/kudari-gnome
%{_datadir}/applications/io.github.marcjose.kudari.gnome.desktop
%{extension}
%{_datadir}/icons/hicolor/scalable/apps/io.github.marcjose.kudari.gnome*.svg
%{_datadir}/metainfo/io.github.marcjose.kudari.gnome.metainfo.xml
%{_mandir}/man1/kudari-gnome.1*
