# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: CC0-1.0
#
# One spec for Fedora and openSUSE: the build dependencies go by the names of their CMake
# packages, which both provide. tools/linux-package.sh builds it from the source tarball of a
# release, with the version from --define "version X.Y.Z"; Rust comes from rustup, the crates
# from the tarball.

Name:           kudari
Version:        %{version}
Release:        1%{?dist}
Summary:        Drop-down terminal for KDE Plasma on Wayland
License:        MIT
URL:            https://github.com/MarcJose/kudari
Source0:        %{url}/releases/download/v%{version}/kudari-%{version}.tar.xz
ExclusiveArch:  x86_64

# Cargo builds the program as Cargo.toml says, with symbols already stripped: there is
# nothing for a package of debug symbols.
%global debug_package %{nil}

BuildRequires:  clang
BuildRequires:  cmake
BuildRequires:  extra-cmake-modules
BuildRequires:  gcc-c++
BuildRequires:  gettext
BuildRequires:  cmake(KF6ColorScheme)
BuildRequires:  cmake(KF6Config)
BuildRequires:  cmake(KF6ConfigWidgets)
BuildRequires:  cmake(KF6CoreAddons)
BuildRequires:  cmake(KF6Crash)
BuildRequires:  cmake(KF6DocTools)
BuildRequires:  cmake(KF6GlobalAccel)
BuildRequires:  cmake(KF6I18n)
BuildRequires:  cmake(KF6KIO)
BuildRequires:  cmake(KF6Notifications)
BuildRequires:  cmake(KF6NotifyConfig)
BuildRequires:  cmake(KF6Service)
BuildRequires:  cmake(KF6StatusNotifierItem)
BuildRequires:  cmake(KF6WidgetsAddons)
BuildRequires:  cmake(KF6WindowSystem)
BuildRequires:  cmake(KF6XmlGui)
BuildRequires:  cmake(KWayland)
BuildRequires:  cmake(LayerShellQt)
# Every Qt module that the program links, as build.rs and crates/qt/build.rs name them:
# cxx-qt reads their .prl files, which openSUSE ships in a package for each module. The
# private headers of QtGui and QtQuick are for crates/qt/cpp/qtbridge.cpp.
BuildRequires:  cmake(Qt6Core)
BuildRequires:  cmake(Qt6DBus)
BuildRequires:  cmake(Qt6GuiPrivate)
BuildRequires:  cmake(Qt6Network)
BuildRequires:  cmake(Qt6PrintSupport)
BuildRequires:  cmake(Qt6Quick)
BuildRequires:  cmake(Qt6QuickPrivate)
BuildRequires:  cmake(Qt6QuickControls2)
BuildRequires:  cmake(Qt6Svg)
BuildRequires:  cmake(Qt6WaylandClient)
BuildRequires:  cmake(Qt6Widgets)
BuildRequires:  pkgconfig(wayland-client)

# The libraries come by themselves; the QML modules and the style, which Kudari loads at run
# time, are named here.
@QML_REQUIRES@

%description
Kudari slides down from the top of the screen at the press of a key. It is a
rewrite of Yakuake in Rust, with tabs and split terminals in the colors of the
Plasma theme. It runs on Sway, Hyprland and niri as well; for COSMIC and GNOME,
there are kudari-cosmic and kudari-gnome.

%prep
%autosetup -p1

%build
%cmake
%cmake_build

%install
%cmake_install
%find_lang %{name}

# CMake installs the licenses into the folder of the documentation, where tools/dist.sh
# verify expects them; they are marked as licenses there rather than copied.
%files -f %{name}.lang
# Where CMake installs them; openSUSE's %%{_docdir} is /usr/share/doc/packages.
%dir %{_datadir}/doc/kudari
%license %{_datadir}/doc/kudari/MIT.txt
%license %{_datadir}/doc/kudari/THIRD_PARTY_LICENSES
%{_bindir}/kudari
%{_datadir}/applications/io.github.marcjose.kudari.desktop
%{_datadir}/dbus-1/services/io.github.marcjose.kudari.service
%{_datadir}/icons/hicolor/scalable/apps/io.github.marcjose.kudari*.svg
%{_datadir}/knotifications6/kudari.notifyrc
%{_datadir}/metainfo/io.github.marcjose.kudari.metainfo.xml
%{_mandir}/man1/kudari.1*
