#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Checks that commit subjects follow Conventional Commits (https://www.conventionalcommits.org),
from which git-cliff writes the changelog and tools/release.py picks the next version:

    tools/commit-subject.py SUBJECT          one subject, such as the title of a pull request
    tools/commit-subject.py --range A..B     every commit in that range

    feat(terminal): open file links in the editor
    fix!: keep the settings of Yakuake on import       (! marks a breaking change)

The commit-msg hook and the workflow for pull requests both use it.
"""

import re
import subprocess
import sys

TYPES = "feat|fix|perf|refactor|docs|test|build|ci|chore|style|revert"
MAX_LENGTH = 100
# Merges, reverts and the commits of `--fixup` that Git writes itself pass as they are.
WRITTEN_BY_GIT = re.compile(r'^(Merge |Revert "|fixup! |squash! |amend! )')
CONVENTIONAL = re.compile(rf"^({TYPES})(\([a-z0-9-]+\))?!?: [^ ]")


def problem(subject):
    """The problem with a subject, or None."""
    if WRITTEN_BY_GIT.match(subject):
        return None
    if not CONVENTIONAL.match(subject):
        return "does not follow Conventional Commits"
    if len(subject) > MAX_LENGTH:
        return f"is longer than {MAX_LENGTH} characters"
    return None


def explain():
    print(f'''Expected "type(scope): description", the scope being optional, with type one of
    {TYPES}
for example "feat(tabs): close a tab with a middle click" or "fix: keep the window height".''',
          file=sys.stderr)


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def main(args):
    if args[:1] == ["--range"]:
        if len(args) != 2:
            print("usage: tools/commit-subject.py --range A..B", file=sys.stderr)
            return 2
        try:
            commits = git("rev-list", "--reverse", args[1]).split()
        except subprocess.CalledProcessError as error:
            # A range Git does not know stops the check, with the message of Git.
            sys.stderr.write(error.stderr)
            return error.returncode
        failed = False
        for commit in commits:
            subject = git("log", "-1", "--format=%s", commit).rstrip("\n")
            found = problem(subject)
            if found:
                short = git("rev-parse", "--short", commit).strip()
                print(f"commit {short} {found}:\n    {subject}", file=sys.stderr)
                failed = True
        if failed:
            explain()
            return 1
        return 0
    if len(args) != 1:
        print("usage: tools/commit-subject.py SUBJECT | --range A..B", file=sys.stderr)
        return 2
    found = problem(args[0])
    if found:
        print(f"the subject {found}:\n    {args[0]}", file=sys.stderr)
        explain()
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
