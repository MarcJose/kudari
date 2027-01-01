#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""The checks of .github/workflows/security.yml, run on your own computer:

    tools/security.py

Secrets in the whole history (`gitleaks`, `betterleaks`, `trufflehog`), known vulnerabilities and
malicious crates, licenses and sources of the dependencies (`cargo-deny`, `osv-scanner`), the workflows
(`actionlint`, `zizmor`) and the shell scripts (`shellcheck`). A tool that is not installed is
skipped and reported.
"""

import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Those beside the workspace of the root, each with its own lock file.
OTHER_WORKSPACES = ("fuzz", "crates/cosmic", "crates/gnome", "crates/macos")
skipped = []


def have(tool):
    if shutil.which(tool):
        return True
    skipped.append(tool)
    print(f"(skipped: {tool} is not installed)", flush=True)
    return False


def run(*command):
    """Runs a check; a failing one ends the script with its status."""
    status = subprocess.run(command, cwd=ROOT).returncode
    if status:
        sys.exit(status)


def main():
    os.chdir(ROOT)
    print("== Secrets", flush=True)
    if have("gitleaks"):
        run("gitleaks", "git", "--no-banner", "--redact", "--verbose", "--exit-code", "1",
            "--log-level", "warn", ".")
    # The successor of `gitleaks`, with rules of its own.
    if have("betterleaks"):
        run("betterleaks", "git", "--no-banner", "--redact", "--log-level", "warn", ".")
    # Not `--no-update`: the `trufflehog-bin` package of the AUR passes it already and refuses it
    # twice.
    if have("trufflehog"):
        run("trufflehog", "git", ROOT.as_uri(), "--results=verified,unknown", "--fail",
            "--log-level=-1")

    print("== Dependencies", flush=True)
    if subprocess.run(["cargo", "deny", "--version"], capture_output=True).returncode == 0:
        run("cargo", "deny", "--locked", "check", "--hide-inclusion-graph")
        # The other workspaces, each by the rules of its own deny.toml.
        for folder in OTHER_WORKSPACES:
            run("cargo", "deny", "--manifest-path", f"{folder}/Cargo.toml", "--locked", "check",
                "--hide-inclusion-graph")
    else:
        skipped.append("cargo-deny")
        print("(skipped: cargo-deny is not installed)", flush=True)
    if have("osv-scanner"):
        locks = ["Cargo.lock", *(f"{folder}/Cargo.lock" for folder in OTHER_WORKSPACES)]
        run("osv-scanner", "scan", "source", *(part for lock in locks for part in ("--lockfile", lock)))

    print("== Workflows", flush=True)
    if have("actionlint"):
        run("actionlint")
    # Without a token `zizmor` leaves out the audits that ask GitHub.
    if have("zizmor"):
        run("zizmor", "--offline", ".github")

    print("== Shell scripts", flush=True)
    if have("shellcheck"):
        scripts = subprocess.run(["git", "ls-files", "-z", "*.sh", ".githooks/*"], check=True,
                                 capture_output=True, text=True).stdout.split("\0")
        run("shellcheck", *[script for script in scripts if script])

    if skipped:
        print("Security checks passed, but these were skipped: " + " ".join(skipped))
    else:
        print("Security checks passed.")


if __name__ == "__main__":
    main()
