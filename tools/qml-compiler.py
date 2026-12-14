#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Tells which bindings and functions of the QML the QML compiler does not turn into C++: they
run in the interpreter of QML instead, which is slower. A report to compare before and after
a change of the QML, not a check: it fails on nothing.

    tools/qml-compiler.py [--list]

It counts them for each file, the most first; --list also names each one. It needs a build
in the target directory, as tests/check.py does, for the QML modules of cxx-qt.
"""

import os
import re
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

from qt_tools import env_without_logging_rules, find, forms_qrc, qml_imports

ROOT = Path(__file__).resolve().parent.parent


def main(args):
    if args not in ([], ["--list"]):
        print("Usage: tools/qml-compiler.py [--list]", file=sys.stderr)
        return 2
    os.chdir(ROOT)
    target = Path(os.environ.get("CARGO_TARGET_DIR") or "target")
    modules = target / "cxxqt" / "qml_modules"
    if not modules.is_dir():
        print(f"No QML modules in {target}; build Kudari first.", file=sys.stderr)
        return 1
    files = [path.as_posix() for pattern in ("qml/*.qml", "qml/form/*.qml",
                                             "crates/qt/qml/*.qml")
             for path in sorted(Path().glob(pattern))]
    with tempfile.TemporaryDirectory() as resources:
        # The settings pages import qrc:/qml/form, which each front end fills with its own
        # parts; as in tests/check.py, with those of KDE.
        qrc = forms_qrc(ROOT, Path(resources) / "forms.qrc")
        output = subprocess.run([find("qmllint"), "--compiler", "info", "-I", str(modules),
                                 "-I", qml_imports(), "--resource", str(qrc), *files],
                                env=env_without_logging_rules(), capture_output=True,
                                text=True, check=False)
    found = [line for line in (output.stdout + output.stderr).splitlines()
             if line.endswith("[compiler]")]
    if "--list" in args:
        for line in found:
            print(re.sub(r" \[compiler\]$", "", re.sub(r"^[A-Za-z]*: ", "", line)))
        print()
    print("Not compiled to C++, for each file:")
    counts = Counter(match[1] for line in found
                     if (match := re.match(r"^[A-Za-z]*: ([^:]*):", line)))
    # As `sort -rn` has them: the most first, and among equal counts the names backwards.
    for name, count in sorted(counts.items(), key=lambda item: (item[1], item[0]), reverse=True):
        print(f"{count:7} {name}")
    print(f"{len(found)} in all")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
