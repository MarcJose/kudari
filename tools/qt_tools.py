# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""The tools of Qt that the scripts call, found the same way on Linux and Windows: through
the qmake that `QMAKE` names, the one that cxx-qt builds with."""

import os
import shutil
import subprocess
from pathlib import Path

WINDOWS = os.name == "nt"
QMAKE = os.environ.get("QMAKE") or ("qmake" if WINDOWS else "qmake6")
# Where the tools of Qt 6 lie on Linux distributions that keep them out of PATH.
LINUX_BINS = Path("/usr/lib/qt6/bin")


def qmake_query(name):
    """A value that qmake knows, such as QT_HOST_BINS, or None."""
    try:
        out = subprocess.run([QMAKE, "-query", name], capture_output=True, text=True,
                             check=False)
    except OSError:
        return None
    value = out.stdout.strip()
    return value if out.returncode == 0 and value else None


def is_program(path):
    return Path(path).is_file() and os.access(path, os.X_OK)


def find(tool, *names):
    """A tool of Qt: from the tools that qmake names, by its names in PATH, or where Linux
    distributions keep it. The last guess if none is there, for the message."""
    suffix = ".exe" if WINDOWS else ""
    bins = qmake_query("QT_HOST_BINS")
    if bins and is_program(Path(bins) / f"{tool}{suffix}"):
        return str(Path(bins) / f"{tool}{suffix}")
    for name in (*names, tool):
        found = shutil.which(name)
        if found:
            return found
    return str(LINUX_BINS / tool)


def qml_imports():
    """The directory of the QML modules of Qt."""
    return qmake_query("QT_INSTALL_QML") or "/usr/lib/qt6/qml"


def env_without_logging_rules():
    """The environment without QT_LOGGING_RULES, which would hide or add messages of the
    tools."""
    return {name: value for name, value in os.environ.items() if name != "QT_LOGGING_RULES"}


def forms_qrc(crate, path):
    """Writes a resource file that puts the parts of the settings forms of a front end where
    the settings pages import them, at qrc:/qml/form."""
    entries = "".join(f'<file alias="qml/form/{form.name}">{form}</file>\n'
                      for form in sorted((Path(crate) / "qml" / "form").glob("*.qml")))
    Path(path).write_text(f'<RCC><qresource prefix="/">\n{entries}</qresource></RCC>\n',
                          encoding="utf-8")
    return path
