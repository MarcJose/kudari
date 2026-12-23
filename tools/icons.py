#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Renders the icon of Kudari, data/icons/io.github.marcjose.kudari.svg, into what Windows
needs, as Windows builds have no renderer for SVG: the sizes for the window and the tray,
an .ico with all of them for the program, and the logos of the MSIX package. Also the .icns
of Kudari.app for macOS. KDE installs the SVG itself. Needs rsvg-convert (`librsvg`); run it after changing the SVG.

    tools/icons.py           write the files
    tools/icons.py --check   fail if they differ from what the SVG gives
"""

import argparse
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "data/icons/io.github.marcjose.kudari.svg"
ICONS = Path("crates/windows/icons")
ASSETS = Path("crates/windows/package/Assets")
# The sizes Windows asks for at 100 to 200 % scaling, and the large one of Explorer.
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 256]
# The logos the manifest names, with their edge lengths.
LOGOS = {
    "Square44x44Logo.png": 44,
    "Square44x44Logo.targetsize-44_altform-unplated.png": 44,
    "Square150x150Logo.png": 150,
    "StoreLogo.png": 50,
}
MAC = Path("crates/macos/package/Kudari.icns")
# The images in an .icns by their type, with their edge lengths: some are for screens with two pixels
# a point.
MAC_IMAGES = {b"icp4": 16, b"icp5": 32, b"ic07": 128, b"ic08": 256, b"ic09": 512,
              b"ic11": 32, b"ic12": 64, b"ic13": 256, b"ic14": 512, b"ic10": 1024}
# How much of the edge the tile has in the SVG, and in the icons of macOS, which leave more around it.
TILE, MAC_TILE = 224 / 256, 824 / 1024


def render(size, path, scale=1.0):
    """Renders the icon with `size` pixels a side, which it fills by `scale`."""
    inner = size * scale
    margin = (size - inner) / 2
    subprocess.run(["rsvg-convert", "-w", str(inner), "-h", str(inner), "--page-width", str(size), "--page-height",
                    str(size), "--left", str(margin), "--top", str(margin), "-o", str(path), str(SOURCE)], check=True)


def ico(images):
    """An .ico of PNG images, as Windows reads them since Vista: a header, one entry per
    image, then the images. 256 pixels are written as 0 in the entries."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = len(header) + 16 * len(images)
    entries = b""
    data = b""
    for size, png in images:
        side = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(png), offset + len(data))
        data += png
    return header + entries + data


def icns(images):
    """An .icns of PNG images by their type, as macOS reads them: a header, and before each image its
    type and length."""
    data = b"".join(kind + struct.pack(">I", 8 + len(png)) + png for kind, png in images)
    return b"icns" + struct.pack(">I", 8 + len(data)) + data


def write_all(out):
    """Every file, below `out` at the paths of the repository."""
    (out / ICONS).mkdir(parents=True, exist_ok=True)
    (out / ASSETS).mkdir(parents=True, exist_ok=True)
    images = []
    for size in SIZES:
        path = out / ICONS / f"kudari-{size}.png"
        render(size, path)
        images.append((size, path.read_bytes()))
    (out / ICONS / "kudari.ico").write_bytes(ico(images))
    for name, size in LOGOS.items():
        render(size, out / ASSETS / name)
    (out / MAC).parent.mkdir(parents=True, exist_ok=True)
    images = []
    with tempfile.TemporaryDirectory() as directory:
        for kind, size in MAC_IMAGES.items():
            path = Path(directory) / "icon.png"
            render(size, path, MAC_TILE / TILE)
            images.append((kind, path.read_bytes()))
    (out / MAC).write_bytes(icns(images))


def files():
    return [ICONS / f"kudari-{size}.png" for size in SIZES] + [ICONS / "kudari.ico"] + [ASSETS / name for name in LOGOS] + [MAC]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="fail if the files differ from the SVG")
    arguments = parser.parse_args()
    if not arguments.check:
        write_all(ROOT)
        print(f"{len(files())} files from {SOURCE.relative_to(ROOT)}")
        return 0
    with tempfile.TemporaryDirectory() as directory:
        fresh = Path(directory)
        write_all(fresh)
        stale = [str(path) for path in files() if not (ROOT / path).is_file() or (ROOT / path).read_bytes() != (fresh / path).read_bytes()]
    if stale:
        print("out of date, run tools/icons.py: " + ", ".join(stale), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
