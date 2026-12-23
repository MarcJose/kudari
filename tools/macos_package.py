#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Makes the packages of Kudari for macOS: Kudari.app in a disk image and in a ZIP archive.

    tools/macos_package.py OUTDIR [--debug] [--sbom crates.cdx.json]

Runs on a Mac with Apple silicon, the command line tools of Xcode and Rust. The program has only
the signature without a certificate that macOS asks of every program, so users have to allow its
first start. --debug builds as for tests, which is faster. --sbom puts the SBOM of the crates, from
cargo-cyclonedx, beside the packages.

Writes to OUTDIR: kudari-VERSION-aarch64-macos.dmg, .zip and with --sbom .cdx.json.
"""

import argparse
import json
import os
import platform
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATE = ROOT / "crates/macos"
IDENTIFIER = "io.github.marcjose.kudari"
# The oldest macOS that Kudari runs on.
SYSTEM = "15.0"
# What macOS asks the user before a program gets it. It takes a program in a terminal for a part of
# Kudari, and refuses or even ends it where Kudari does not say what for.
ASKED = [
    "NSAppleEventsUsageDescription",
    "NSAudioCaptureUsageDescription",
    "NSBluetoothAlwaysUsageDescription",
    "NSCalendarsFullAccessUsageDescription",
    "NSCameraUsageDescription",
    "NSContactsUsageDescription",
    "NSDesktopFolderUsageDescription",
    "NSDocumentsFolderUsageDescription",
    "NSDownloadsFolderUsageDescription",
    "NSLocalNetworkUsageDescription",
    "NSLocationUsageDescription",
    "NSMicrophoneUsageDescription",
    "NSNetworkVolumesUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSRemindersFullAccessUsageDescription",
    "NSRemovableVolumesUsageDescription",
    "NSSpeechRecognitionUsageDescription",
    "NSSystemAdministrationUsageDescription",
]


def version():
    return re.search(r'^version = "([^"]+)"', (CRATE / "Cargo.toml").read_text(encoding="utf-8"), re.MULTILINE)[1]


def usage():
    """What the questions of macOS say, by language."""
    return json.loads((CRATE / "package/usage.json").read_text(encoding="utf-8"))


def info():
    """The Info.plist."""
    # macOS wants three numbers and nothing after them.
    plain = version().split("-")[0]
    return {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": "kudari",
        "CFBundleIconFile": "Kudari",
        "CFBundleIdentifier": IDENTIFIER,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "Kudari",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": plain,
        "CFBundleVersion": plain,
        "LSApplicationCategoryType": "public.app-category.developer-tools",
        "LSMinimumSystemVersion": SYSTEM,
        # The icon in the menu bar is enough, also while Kudari starts.
        "LSUIElement": True,
        "NSHighResolutionCapable": True,
        "NSHumanReadableCopyright": "© 2026 Marc Jose. MIT License.",
        **dict.fromkeys(ASKED, usage()["en"]),
    }


def build(debug):
    """Builds the program, and gives its path."""
    profile = "dev" if debug else "release"
    subprocess.run(["cargo", "+stable", "build", "--locked", "--profile", profile], cwd=CRATE, check=True,
                   env=dict(os.environ, MACOSX_DEPLOYMENT_TARGET=SYSTEM))
    metadata = subprocess.check_output(["cargo", "+stable", "metadata", "--format-version", "1", "--no-deps"], cwd=CRATE)
    return Path(json.loads(metadata)["target_directory"]) / ("debug" if debug else "release") / "kudari-macos"


def bundle(program, app):
    """Puts Kudari.app together."""
    contents, resources = app / "Contents", app / "Contents/Resources"
    (contents / "MacOS").mkdir(parents=True)
    resources.mkdir()
    (contents / "Info.plist").write_bytes(plistlib.dumps(info()))
    shutil.copy(program, contents / "MacOS/kudari")
    shutil.copy(CRATE / "package/Kudari.icns", resources)
    shutil.copy(ROOT / "LICENSE", resources / "LICENSE.txt")
    shutil.copy(ROOT / "THIRD_PARTY_LICENSES-macos", resources / "THIRD_PARTY_LICENSES.txt")
    # The folders also tell macOS the languages of Kudari.
    for language, text in usage().items():
        folder = resources / f"{language.replace('_', '-')}.lproj"
        folder.mkdir()
        (folder / "InfoPlist.strings").write_bytes(plistlib.dumps(dict.fromkeys(ASKED, text)))
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("out", type=Path)
    parser.add_argument("--debug", action="store_true", help="build as for tests")
    parser.add_argument("--sbom", type=Path, help="the SBOM of the crates")
    arguments = parser.parse_args()
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        sys.exit("macos_package: this needs a Mac with Apple silicon")
    out = arguments.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    name = f"kudari-{version()}-aarch64-macos"
    program = build(arguments.debug)
    with tempfile.TemporaryDirectory() as directory:
        stage = Path(directory) / "Kudari"
        app = stage / "Kudari.app"
        bundle(program, app)
        archive, image = out / f"{name}.zip", out / f"{name}.dmg"
        archive.unlink(missing_ok=True)
        subprocess.run(["ditto", "-c", "-k", "--keepParent", app, archive], check=True)
        # To drag Kudari onto, as in the images of other programs.
        (stage / "Applications").symlink_to("/Applications")
        subprocess.run(["hdiutil", "create", "-quiet", "-ov", "-volname", "Kudari", "-srcfolder", stage, "-format",
                        "ULFO", image], check=True)
    if arguments.sbom:
        shutil.copy(arguments.sbom, out / f"{name}.cdx.json")
    for file in sorted(out.glob(f"{name}*")):
        print(file)


if __name__ == "__main__":
    main()
