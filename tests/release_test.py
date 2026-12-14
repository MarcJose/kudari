#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""tools/release.py raises the version in every file that holds it, the lock file of the fuzz
targets among them, commits each of those files, and its check finds one left behind. The
tool writes in a clone of the repository, so nothing here changes. tests/check.py runs this.

    tests/release_test.py
"""

import importlib.util
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VERSION = "99.0.0"
CORE = re.compile(r'^name = "kudari-core"\nversion = "([^"]+)"', re.MULTILINE)


def git(*arguments, cwd):
    result = subprocess.run(("git", *arguments), check=False, cwd=cwd, text=True, capture_output=True)
    if result.returncode != 0:
        sys.exit(f"release_test: git {' '.join(arguments)} failed:\n{result.stderr}")
    return result.stdout


def load(path):
    """The release tool at path, whose files are those of the folder it lies in."""
    spec = importlib.util.spec_from_file_location("release_under_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main():
    failures = []
    with tempfile.TemporaryDirectory() as temp:
        clone = Path(temp) / "kudari"
        git("clone", "--quiet", "--no-hardlinks", str(ROOT), str(clone), cwd=temp)
        # The tool as it is in the working tree. A section of the changelog for the version
        # lets the tool date it, rather than ask git-cliff for one.
        shutil.copy(ROOT / "tools" / "release.py", clone / "tools" / "release.py")
        changelog = clone / "CHANGELOG.md"
        text = changelog.read_text()
        first = text.index("\n## [") + 1
        changelog.write_text(text[:first] + f"## [{VERSION}] - unreleased\n\n- A test.\n\n" + text[first:])
        git("add", "--all", cwd=clone)

        release = load(clone / "tools" / "release.py")
        release.write(VERSION, "2099-01-01")
        found = CORE.search((clone / "fuzz" / "Cargo.lock").read_text()).group(1)
        if found != VERSION:
            failures.append(f"fuzz/Cargo.lock has kudari-core {found}, not {VERSION}")
        problems = release.check(f"v{VERSION}")
        if problems:
            failures.append("the check fails right after the release: " + "; ".join(problems))
        committed = {path.relative_to(clone).as_posix() for path in release.FILES}
        changed = set(git("diff", "--name-only", cwd=clone).split())
        if changed - committed:
            failures.append(f"the release changes files it does not commit: {sorted(changed - committed)}")

        # The check finds a lock file of the fuzz targets left at the old version.
        fuzz_lock = clone / "fuzz" / "Cargo.lock"
        fuzz_lock.write_text(CORE.sub('name = "kudari-core"\nversion = "0.0.1"', fuzz_lock.read_text()))
        if not any("fuzz lock file has version 0.0.1" in problem for problem in release.check()):
            failures.append("the check misses a stale fuzz/Cargo.lock")

    for failure in failures:
        print(f"FAIL  {failure}")
    if failures:
        return 1
    print("release_test: the release raises every version, and the check finds a stale one")
    return 0


if __name__ == "__main__":
    sys.exit(main())
