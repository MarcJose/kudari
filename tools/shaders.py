#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Bakes the shaders of crates/qt/shaders into the .qsb files next to them, with the variants
for every backend of Qt Quick: builds take those and need no Qt Shader Tools. In the format
of Qt 6.5, which every Qt that Kudari builds with reads.

    tools/shaders.py           bakes them
    tools/shaders.py --check   tells whether they match their sources, as tests/check.py asks
"""

import subprocess
import sys
import tempfile
from pathlib import Path

from qt_tools import find, is_program

ROOT = Path(__file__).resolve().parent.parent


def main(args):
    if args not in ([], ["--check"]):
        print("usage: tools/shaders.py [--check]", file=sys.stderr)
        return 2
    check = args == ["--check"]
    qsb = find("qsb", "qsb6")
    if not is_program(qsb):
        print("qsb of Qt Shader Tools 6 is missing", file=sys.stderr)
        return 1
    status = 0
    shaders = ROOT / "crates" / "qt" / "shaders"
    with tempfile.TemporaryDirectory() as work:
        out = Path(work) / "out.qsb"
        for source in sorted(shaders.glob("*.vert")) + sorted(shaders.glob("*.frag")):
            subprocess.run([qsb, "--qt6", "-b", "--qsbversion", "65", "-o", str(out),
                            str(source)], check=True)
            baked = source.with_name(source.name + ".qsb")
            name = baked.relative_to(ROOT).as_posix()
            if not check:
                baked.write_bytes(out.read_bytes())
            elif not baked.exists() or baked.read_bytes() != out.read_bytes():
                print(f"{name} does not match {source.relative_to(ROOT).as_posix()}: "
                      "run tools/shaders.py", file=sys.stderr)
                status = 1
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
