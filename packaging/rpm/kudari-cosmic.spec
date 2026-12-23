# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: CC0-1.0
#
# One spec for Fedora and openSUSE. tools/linux-package.sh builds it from the source tarball of a
# release, with the version from --define "version X.Y.Z"; Rust comes from rustup, the crates
# from the tarball.

Name:           kudari-cosmic
Version:        %{version}
Release:        1%{?dist}
Summary:        Drop-down terminal for the COSMIC desktop
License:        MIT AND Apache-2.0 AND MPL-2.0
URL:            https://github.com/MarcJose/kudari
Source0:        %{url}/releases/download/v%{version}/kudari-cosmic-%{version}.tar.xz
ExclusiveArch:  x86_64

# Cargo builds the program as Cargo.toml says, with symbols already stripped: there is
# nothing for a package of debug symbols.
%global debug_package %{nil}

BuildRequires:  gcc
BuildRequires:  pkgconfig(xkbcommon)

# The libraries that the program links come by themselves; those that it loads as it starts are
# named here.
Requires:       libEGL.so.1()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libwayland-egl.so.1()(64bit)
# A branding package on openSUSE, which rpmlint does not let a package require.
%if 0%{?fedora}
Requires:       hicolor-icon-theme
%endif
Recommends:     libvulkan.so.1()(64bit)

%description
Kudari slides down from the top of the screen at the press of a key. It is a
rewrite of Yakuake in Rust, with tabs, split terminals, and the controls and
colors of COSMIC.

%prep
%autosetup -p1

%build
cd crates/cosmic
CARGO_TARGET_DIR=target cargo build --release --locked

%install
DESTDIR=%{buildroot} tools/install-interface.sh cosmic crates/cosmic/target/release/kudari-cosmic %{_prefix}

# The licenses are in the folder of the documentation, where tools/dist.sh verify expects them;
# they are marked as licenses there rather than copied.
%files
# openSUSE's %%{_docdir} is /usr/share/doc/packages.
%dir %{_datadir}/doc/kudari-cosmic
%license %{_datadir}/doc/kudari-cosmic/MIT.txt
%license %{_datadir}/doc/kudari-cosmic/THIRD_PARTY_LICENSES
%{_bindir}/kudari-cosmic
%{_datadir}/applications/io.github.marcjose.kudari.cosmic.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.marcjose.kudari.cosmic*.svg
%{_datadir}/metainfo/io.github.marcjose.kudari.cosmic.metainfo.xml
%{_mandir}/man1/kudari-cosmic.1*
