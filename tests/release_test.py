#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""tools/release.py raises the version in every file that holds it, the lock files of the fuzz
targets among them, links the page of the release in the metainfo, commits each of those
files, and its check finds one left behind. The tool writes in a clone of the repository, so
nothing here changes. tests/check.py runs this.

    tests/release_test.py
"""

import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parent.parent
VERSION = "99.0.0"
METAINFOS = tuple(f"data/io.github.marcjose.kudari{name}.metainfo.xml" for name in ("", ".cosmic", ".gnome"))
# What else has the version of an interface that is a package of its own.
INTERFACES = {f"crates/{name}/{file}": f"kudari-{name}"
              for name in ("cosmic", "gnome", "macos") for file in ("Cargo.toml", "Cargo.lock")}
# What users copy the names of files from.
DOCUMENTS = ("README.md", "docs/releases.md", ".github/ISSUE_TEMPLATE/bug.yml", ".github/ISSUE_TEMPLATE/accessibility.yml")
# The lock files of the other workspaces.
LOCKS = ("fuzz/Cargo.lock", "crates/cosmic/Cargo.lock", "crates/gnome/Cargo.lock", "crates/macos/Cargo.lock",
         "crates/winui/Cargo.lock")
# Those of the interfaces for Linux, which use kudari-freedesktop.
LINUX_LOCKS = LOCKS[1:3]
CORE = re.compile(r'^name = "kudari-core"\nversion = "([^"]+)"', re.MULTILINE)
# Crates of the root workspace that the interfaces use beside kudari-core, with its version.
FREEDESKTOP = re.compile(r'^name = "kudari-freedesktop"\nversion = "([^"]+)"', re.MULTILINE)


def git(*arguments, cwd):
    result = subprocess.run(("git", *arguments), check=False, cwd=cwd, text=True, capture_output=True)
    if result.returncode != 0:
        sys.exit(f"release_test: git {' '.join(arguments)} failed:\n{result.stderr}")
    return result.stdout


def forget_the_repository():
    """Git names its repository and index to a hook, such as GIT_DIR in a linked worktree; the
    commands for the clone would write there instead."""
    for name in git("rev-parse", "--local-env-vars", cwd=ROOT).split():
        os.environ.pop(name, None)


def load(path):
    """The release tool at path, whose files are those of the folder it lies in."""
    spec = importlib.util.spec_from_file_location("release_under_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main():
    failures = []
    forget_the_repository()
    staged = git("diff", "--cached", "--raw", cwd=ROOT)
    with tempfile.TemporaryDirectory() as temp:
        clone = Path(temp) / "kudari"
        git("clone", "--quiet", "--no-hardlinks", str(ROOT), str(clone), cwd=temp)
        # The tool and the metainfo it reads as they are in the working tree. A section of the changelog for the version
        # lets the tool date it, rather than ask git-cliff for one.
        for file in ("tools/release.py", *METAINFOS, *INTERFACES, *DOCUMENTS):
            shutil.copy(ROOT / file, clone / file)
        changelog = clone / "CHANGELOG.md"
        text = changelog.read_text()
        first = text.index("\n## [") + 1
        changelog.write_text(text[:first] + f"## [{VERSION}] - unreleased\n\n- A test.\n\n" + text[first:])
        git("add", "--all", cwd=clone)

        release = load(clone / "tools" / "release.py")
        # A pre-release leaves the documents at the latest release, whose files they name.
        before = {name: (clone / name).read_text() for name in DOCUMENTS}
        release.write(f"{VERSION}-rc.1", "2099-01-01")
        if any((clone / name).read_text() != text for name, text in before.items()):
            failures.append("a pre-release changes the documents")
        problems = release.check()
        if problems:
            failures.append("the check fails right after a pre-release: " + "; ".join(problems))
        release.write(VERSION, "2099-01-01")
        if f"kudari-{VERSION}-x86_64-linux.tar.xz" not in (clone / "README.md").read_text():
            failures.append("the README does not name the files of the release")
        for lock in LOCKS:
            found = CORE.search((clone / lock).read_text()).group(1)
            if found != VERSION:
                failures.append(f"{lock} has kudari-core {found}, not {VERSION}")
            freedesktop = FREEDESKTOP.search((clone / lock).read_text())
            if freedesktop and freedesktop.group(1) != VERSION:
                failures.append(f"{lock} has kudari-freedesktop {freedesktop.group(1)}, not {VERSION}")
        if not all(FREEDESKTOP.search((clone / lock).read_text()) for lock in LINUX_LOCKS):
            failures.append("the lock files of the interfaces no longer hold kudari-freedesktop; the test checks nothing")
        for name in METAINFOS:
            entries = ElementTree.fromstring((clone / name).read_text()).findall("releases/release")
            links = {entry.get("version"): entry.findtext("url[@type='details']") for entry in entries}
            page = "https://github.com/MarcJose/kudari/releases/tag/v"
            if next(iter(links)) != VERSION or any(link != page + version.replace("~", "-") for version, link in links.items()):
                failures.append(f"{name} does not link the page of each release, the new one first: {links}")
        for name, package in INTERFACES.items():
            own = rf'^name = "{package}"\n(description = .*\n)?version = "{VERSION}"'
            if not re.search(own, (clone / name).read_text(), re.MULTILINE):
                failures.append(f"{name} does not have {package} {VERSION}")
        problems = release.check(f"v{VERSION}")
        if problems:
            failures.append("the check fails right after the release: " + "; ".join(problems))
        committed = {path.relative_to(clone).as_posix() for path in release.FILES}
        changed = set(git("diff", "--name-only", cwd=clone).split())
        if changed - committed:
            failures.append(f"the release changes files it does not commit: {sorted(changed - committed)}")

        # The check finds a lock file of another workspace left at the old version.
        for lock in LOCKS:
            path = clone / lock
            path.write_text(CORE.sub('name = "kudari-core"\nversion = "0.0.1"', path.read_text()))
            if not any(f"{lock} has version 0.0.1" in problem for problem in release.check()):
                failures.append(f"the check misses a stale {lock}")
            right = path.read_text()
            path.write_text(FREEDESKTOP.sub('name = "kudari-freedesktop"\nversion = "0.0.1"', right))
            if FREEDESKTOP.search(right) and not any(
                    f"kudari-freedesktop in {lock} has version 0.0.1" in problem for problem in release.check()):
                failures.append(f"the check misses a stale kudari-freedesktop in {lock}")

        # A document with the files of another release, or with none.
        for name in DOCUMENTS:
            path = clone / name
            right = path.read_text()
            for stale in ("0.0.1", "X.Y.Z"):
                path.write_text(right.replace(VERSION, stale))
                if not any(problem.startswith(f"{name} names version") for problem in release.check()):
                    failures.append(f"the check misses {stale} in {name}")
            path.write_text(right)

        # One of those interfaces left behind, in each of its files.
        for name, package in INTERFACES.items():
            path = clone / name
            right = path.read_text()
            path.write_text(re.sub(rf'^version = "{VERSION}"', 'version = "0.0.1"', right, flags=re.MULTILINE))
            folder = name.rsplit("/", 1)[0]
            if not any((folder in problem or package in problem) and "0.0.1" in problem for problem in release.check()):
                failures.append(f"the check misses a stale version of {package} in {name}")
            path.write_text(right)
        for name, file in release.INTERFACE_METAINFOS.items():
            file.write_text(file.read_text().replace('date="2099-01-01"', 'date="2098-01-01"'))
            if not any(f"the metainfo of kudari-{name}" in problem for problem in release.check()):
                failures.append(f"the check misses another date in the metainfo of kudari-{name}")

        # And a link to the page of another release.
        stale = release.METAINFO.read_text().replace(f"/tag/v{VERSION}<", "/tag/v0.0.1<")
        release.METAINFO.write_text(stale)
        if not any("the metainfo links" in problem for problem in release.check()):
            failures.append("the check misses a link to the page of another release")

    if git("diff", "--cached", "--raw", cwd=ROOT) != staged:
        failures.append("the test stages changes in this repository, not only in its clone")

    for failure in failures:
        print(f"FAIL  {failure}")
    if failures:
        return 1
    print("release_test: the release raises every version, and the check finds a stale one")
    return 0


if __name__ == "__main__":
    sys.exit(main())
