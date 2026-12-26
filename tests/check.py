#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Everything that has to pass before a commit. Used by the CI as well.

    tests/check.py

It also checks the version, the tests of the copy of `vte` and, where Qt Shader Tools are
installed, the baked shaders. On Windows it runs what is there to check: the version, the
generated files, the translations, the rights of the workflows, formatting, the lints and
unit tests of the core and the Windows front end as the CI builds them, the shaders and the
prose. The third-party licenses, the tests of the
bench, the packages of the AUR, the C++ warnings, the QML and the man page need files and
tools of Linux and KDE and stay with the run on Linux. The QML of both front ends is checked
there, against the QML modules of the KDE build.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
# pylint: disable-next=wrong-import-position
from qt_tools import (env_without_logging_rules, find, forms_qrc, is_program,  # noqa: E402
                      qmake_query, qml_imports)

ROOT = Path(__file__).resolve().parent.parent
WINDOWS = os.name == "nt"
PYTHON = sys.executable
TARGET = Path(os.environ.get("CARGO_TARGET_DIR") or "target")


class Failed(Exception):
    """A command of a check failed; its output is shown already."""


def step(title):
    print(f"== {title}", flush=True)


def run(*command, **options):
    """Runs a command with its output on the terminal; a failing one ends the script."""
    status = subprocess.run(command, **options).returncode
    if status:
        print(f"Failed: {' '.join(map(str, command))}", file=sys.stderr)
        sys.exit(status)


def missing_tools(qmllint):
    # The tools of the checks, before any of them runs: a missing one would stop them
    # halfway with no more than "command not found". CONTRIBUTING.md names where they come
    # from.
    tools = ["vale"] if WINDOWS else ["namcap", "makepkg", "vale", "g++", "checkXML6",
                                      "xsltproc"]
    missing = [tool for tool in tools if not shutil.which(tool)]
    if not WINDOWS and not is_program(qmllint):
        missing.append(qmllint)
    try:
        import yaml  # noqa: F401  # pylint: disable=unused-import,import-outside-toplevel
    except ImportError:
        missing.append("PyYAML")
    if not WINDOWS:
        try:
            import markdown_it  # noqa: F401  # pylint: disable=unused-import,import-outside-toplevel
        except ImportError:
            missing.append("markdown-it-py")
    return missing


def newest_generated(header, crate):
    """The directory of the code that cxx-qt generated for a crate: the newest one, as other
    builds in the target directory can be older."""
    found = [path for path in TARGET.rglob(header)
             if path.parent.name == "src" and path.parent.parent.name == crate]
    if not found:
        raise FileNotFoundError(f"no {header} of {crate} under {TARGET}; build first")
    return max(found, key=lambda path: path.stat().st_mtime).parent.parent.parent


class Check:
    """One of the checks after the Rust ones. They need nothing of each other and run side
    by side, each with its output kept until it is shown in order."""

    def __init__(self, title, function):
        self.title, self.function = title, function
        self.output, self.ok = [], True

    def sh(self, *command, stdin=None, env=None):
        """Runs a command of the check; a failing one ends the check."""
        result = subprocess.run(command, stdin=stdin, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True, errors="replace")
        self.output.append(result.stdout)
        if result.returncode:
            raise Failed

    def __call__(self):
        try:
            self.function(self)
        except Failed:
            self.ok = False
        except Exception as error:  # pylint: disable=broad-exception-caught
            self.output.append(f"{error}\n")
            self.ok = False


def cpp_warnings(check):
    # The headers of Qt and KDE are system headers here: only the code of Kudari counts. Where
    # build.rs takes them from as well: the qmake of cxx-qt and the frameworks of CMake.
    qt_headers = qmake_query("QT_INSTALL_HEADERS") or "/usr/include/qt6"
    includes = ["-isystem", qt_headers]
    # The private headers of QtCore and QtGui, for the key mapper of qtbridge.cpp, and of
    # QtQml and QtQuick, for its accessible terminal.
    qt_version = qmake_query("QT_VERSION") or ""
    for module in ("QtCore", "QtGui", "QtQml", "QtQuick"):
        includes += ["-isystem", f"{qt_headers}/{module}/{qt_version}",
                     "-isystem", f"{qt_headers}/{module}/{qt_version}/{module}"]
    kf6 = Path(os.environ.get("KUDARI_KF6_PREFIX") or "/usr") / "include"
    modules = sorted(Path(qt_headers).glob("Qt*")) + sorted((kf6 / "KF6").glob("*"))
    for module in modules + [kf6 / "KWayland"]:
        if module.is_dir():
            includes += ["-isystem", str(module)]
    for source, header, crate in (("cpp/kdebridge.cpp", "kde.cxx.h", "kudari"),
                                  ("crates/qt/cpp/qtbridge.cpp", "qt.cxx.h", "kudari-qt"),
                                  ("crates/windows/cpp/winbridge.cpp", "win.cxx.h",
                                   "kudari-windows")):
        generated = newest_generated(header, crate)
        check.sh("g++", "-std=c++17", "-fPIC", "-fsyntax-only", f"-I{Path(source).parent}",
                 f"-I{generated}", "-DQT_GUI_LIB", "-DQT_WIDGETS_LIB", "-DQT_CORE_LIB", *includes,
                 "-Wall", "-Wextra", "-Wshadow", "-Wconversion", "-Wsign-conversion",
                 "-Wold-style-cast", "-Wnon-virtual-dtor", "-Woverloaded-virtual",
                 "-Wno-unused-parameter", "-Werror", source)


def qml_checks(check, qmllint, resources):
    # Qt's linter cannot see into the types of cxx-qt, so these categories only give false
    # alarms. `pragma ComponentBehavior: Bound` and the QML compiler in the build cover part
    # of them.
    env = env_without_logging_rules()
    qml = qml_imports()

    def lint(*args):
        check.sh(qmllint, "--max-warnings", "0", "--import", "disable",
                 "--unresolved-type", "disable", "--missing-property", "disable",
                 "--missing-type", "disable", "--incompatible-type", "disable",
                 "--unqualified", "disable", "-I", str(TARGET / "cxxqt" / "qml_modules"),
                 "-I", qml, *args, env=env)

    def files(pattern):
        return sorted(str(path.relative_to(ROOT)) for path in ROOT.glob(pattern))

    lint(*files("qml/*.qml"), *files("qml/form/*.qml"), *files("crates/windows/qml/form/*.qml"))
    # The settings pages import qrc:/qml/form, which each front end fills with the parts of
    # its forms; they are checked against those of both, and the QML of Windows against its
    # own.
    for crate in (ROOT, ROOT / "crates" / "windows"):
        qrc = forms_qrc(crate, resources / f"{crate.name}.qrc")
        extra = files("crates/windows/qml/*.qml") if crate != ROOT else []
        lint("--resource", str(qrc), *files("crates/qt/qml/*.qml"), *extra)


def prose(check, resources):
    # The English of the documentation and of the comments, as .vale.ini describes. Vale
    # 3.27 and later read the comments in code through grammars that `vale sync` downloads
    # once; that comes before the checks start.
    listed = subprocess.run(["git", "ls-files", "-z", "*.md", "*.rs", "*.cpp", "*.h", "*.py",
                             "*.qml", "*.ps1", ":(exclude,glob)third_party/*/**"],
                            check=True, capture_output=True, text=True).stdout
    paths = [path for path in listed.split("\0") if path]
    # In parts, so that no command line grows past the limit of Windows.
    for start in range(0, len(paths), 200):
        check.sh("vale", "--no-wrap", *paths[start:start + 200])
    # The pages of the website, for the texts that tools/website.py adds to the documents.
    if not WINDOWS:
        site = resources / "site"
        check.sh(PYTHON, "tools/website.py", str(site))
        check.sh("vale", "--config", ".vale.ini", "--no-wrap", *map(str, sorted(site.glob("*.html"))))


def man_page(check, resources):
    check.sh("checkXML6", "docs/man-kudari.1.docbook")
    # Its English as well, turned into HTML with the entities of KDocTools resolved.
    # `xsltproc` reports an entity it cannot resolve but still succeeds, so any message of it
    # fails here.
    man = resources / "man"
    man.mkdir()
    env = dict(os.environ,
               XML_CATALOG_FILES="/usr/share/kf6/kdoctools/customization/catalog.xml")
    with open(man / "page.html", "w", encoding="utf-8") as page, \
            open(man / "errors", "w", encoding="utf-8") as errors:
        subprocess.run(["xsltproc", "--nonet", ".vale/docbook.xsl",
                        "docs/man-kudari.1.docbook"], stdout=page, stderr=errors, env=env,
                       check=False)
    message = (man / "errors").read_text(encoding="utf-8", errors="replace")
    if message:
        check.output.append(message)
        raise Failed
    with open(man / "page.html", encoding="utf-8") as page:
        check.sh("vale", "--ext=.html", "--no-wrap", stdin=page)


def vale_needs_sync():
    if (ROOT / ".vale" / "styles" / "config" / "grammars").is_dir():
        return False
    version = subprocess.run(["vale", "--version"], capture_output=True, text=True).stdout
    found = re.search(r"(\d+)\.(\d+)", version)
    return bool(found) and (int(found[1]), int(found[2])) >= (3, 27)


def main():
    os.chdir(ROOT)
    # `qmllint` lies among the tools of Qt, which qmake names, the one that cxx-qt builds with.
    qmllint = find("qmllint")
    missing = missing_tools(qmllint)
    if missing:
        print(f"The checks need: {' '.join(missing)}; see Setting up in CONTRIBUTING.md.",
              file=sys.stderr)
        return 1

    step("Version")
    run(PYTHON, "tools/release.py", "--check")

    # The texts of the licenses of some crates come from the SPDX texts of Linux
    # distributions, which Windows does not have.
    if not WINDOWS:
        step("Third-party licenses")
        run(PYTHON, "tools/third_party_licenses.py", "--check")

    step("Generated tables")
    run(PYTHON, "tools/box_drawing.py", "--check")
    # The shaders of frames on the graphics card, where Qt Shader Tools are there to bake
    # them.
    if is_program(find("qsb", "qsb6")):
        run(PYTHON, "tools/shaders.py", "--check")

    step("Translations")
    run(PYTHON, "tools/translations.py", "--check", "--strict", "--quiet")

    # The bench measures through /proc and the clocks of Linux, and so do its tests.
    if not WINDOWS:
        step("Tools")
        run(PYTHON, "tests/bench_test.py")
        run(PYTHON, "tests/update_pins_test.py")
        step("Website")
        run(PYTHON, "tests/website_test.py")

    step("Rights of called workflows")
    run(PYTHON, "tests/workflow_permissions.py")

    if not WINDOWS:
        step("Packages for the AUR")
        run(PYTHON, "tools/aur.py", "--check")
        for pkgbuild in sorted(ROOT.glob("packaging/aur/*/PKGBUILD")):
            findings = subprocess.run(["namcap", str(pkgbuild)], capture_output=True,
                                      text=True).stdout.strip()
            if findings:
                print(findings)
                return 1

    step("Formatting")
    run("cargo", "fmt", "--all", "--check")

    if WINDOWS:
        # The packages the CI builds on Windows; the KDE front end does not build there.
        packages = ["--package", "kudari-core", "--package", "kudari-qt",
                    "--package", "kudari-windows"]
        step("Rust lints")
        run("cargo", "clippy", "--locked", *packages, "--all-targets", "--", "-D", "warnings")
        step("Rust documentation")
        run("cargo", "doc", "--locked", *packages, "--no-deps", "--document-private-items")
        step("Unit tests")
        run("cargo", "test", "--locked", *packages)
    else:
        step("Rust lints")
        run("cargo", "clippy", "--locked", "--workspace", "--all-targets", "--features",
            "test-hooks", "--", "-D", "warnings")
        # Links that lead nowhere and broken Markdown, which clippy and Vale do not see.
        step("Rust documentation")
        run("cargo", "doc", "--locked", "--workspace", "--no-deps", "--document-private-items",
            "--features", "test-hooks")
        step("Unit tests")
        # With the features of the lints: the build scripts of cxx-qt, which run `moc` and the
        # QML compiler, then run once and not again for a second set. The counters come with
        # them, and so do their tests. The CI builds without them, as the release does.
        run("cargo", "test", "--locked", "--workspace", "--features", "test-hooks")
    # The parser in third_party/vte is not part of the workspace; its tests compare the ways
    # through the ground state that Kudari changed with the original.
    run("cargo", "test", "--locked", "-p", "kudari-vte")

    # The release tool updates Cargo.lock offline, in a clone of the repository. Without a
    # cache, as for a release, cargo has the index for that only once the builds above ran.
    step("Release tool")
    run(PYTHON, "tests/release_test.py")

    with tempfile.TemporaryDirectory() as temporary:
        resources = Path(temporary)
        # `vale sync` writes where the other runs of Vale read: it comes before them.
        if vale_needs_sync():
            run("vale", "sync")
        checks = [Check("Prose", lambda check: prose(check, resources))]
        if not WINDOWS:
            checks = [Check("C++ warnings", cpp_warnings),
                      Check("QML", lambda check: qml_checks(check, qmllint, resources)),
                      *checks, Check("Man page", lambda check: man_page(check, resources))]
        threads = [threading.Thread(target=check) for check in checks]
        for thread in threads:
            thread.start()
        failed = []
        for check, thread in zip(checks, threads):
            step(check.title)
            thread.join()
            sys.stdout.write("".join(check.output))
            sys.stdout.flush()
            if not check.ok:
                failed.append(check.title)
    if failed:
        print(f"Failed: {'; '.join(failed)};", file=sys.stderr)
        return 1

    print("All checks passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
