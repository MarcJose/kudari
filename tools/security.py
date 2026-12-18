#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""The checks of .github/workflows/security.yml, run on your own computer:

    tools/security.py

Secrets in the whole history (`gitleaks`, `trufflehog`), known vulnerabilities and malicious
crates, licenses and sources of the dependencies (`cargo-deny`, `osv-scanner`), the workflows
(`actionlint`, `zizmor`) and the shell scripts (`shellcheck`). A tool that is not installed is
skipped and reported.
"""

import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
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
    # Not `--no-update`: the `trufflehog-bin` package of the AUR passes it already and refuses it
    # twice.
    if have("trufflehog"):
        run("trufflehog", "git", ROOT.as_uri(), "--results=verified,unknown", "--fail",
            "--log-level=-1")

    print("== Dependencies", flush=True)
    if subprocess.run(["cargo", "deny", "--version"], capture_output=True).returncode == 0:
        run("cargo", "deny", "--locked", "check", "--hide-inclusion-graph")
        # The crates of the fuzzing, by the rules of fuzz/deny.toml.
        run("cargo", "deny", "--manifest-path", "fuzz/Cargo.toml", "--locked", "check",
            "--hide-inclusion-graph")
        # Those of the draft with WinUI 3, by the rules of crates/winui/deny.toml.
        run("cargo", "deny", "--manifest-path", "crates/winui/Cargo.toml", "--locked", "check",
            "--hide-inclusion-graph")
    else:
        skipped.append("cargo-deny")
        print("(skipped: cargo-deny is not installed)", flush=True)
    if have("osv-scanner"):
        run("osv-scanner", "scan", "source", "--lockfile", "Cargo.lock", "--lockfile",
            "fuzz/Cargo.lock", "--lockfile", "crates/winui/Cargo.lock")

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
