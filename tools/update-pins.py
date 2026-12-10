#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Renews the container images pinned in the workflows, the package of ConPTY pinned in
tools/windows-package.ps1 and rustup-init pinned in tools/linux-package.sh, which
Dependabot does not see.

    tools/update-pins.py [--check]

The Arch image moves to the newest weekly base image, TruffleHog to its newest release;
each keeps a tag to read and the digest that decides. The images of the distributions that
the .deb and .rpm packages are built in keep their tag and move to its newest digest. ConPTY moves to its newest release
that is no preview, with the SHA-256 of its package, rustup-init to the newest release of
`rustup` with the SHA-256 of the program. --check only reports what is behind.
"""

import argparse
import hashlib
import json
import re
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
PACKAGE = ROOT / "tools" / "windows-package.ps1"
LINUX_PACKAGE = ROOT / "tools" / "linux-package.sh"
RUSTUP = re.compile(r"RustupVersion=([0-9.]+)\nRustupSha256=([0-9a-f]{64})")
RUSTUP_ARCHIVE = "https://static.rust-lang.org/rustup"
CONPTY = re.compile(r"\$ConPtyVersion = '([^']+)'\n\$ConPtySha256 = '([0-9a-f]{64})'")
NUGET = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty"
ARCH = re.compile(r"archlinux:base-[0-9.]+@sha256:[0-9a-f]{64}")
TRUFFLEHOG = re.compile(r"ghcr\.io/trufflesecurity/trufflehog:[0-9.]+@sha256:[0-9a-f]{64}")
DISTRIBUTION = re.compile(r"\b((?:ubuntu|fedora|debian|opensuse/tumbleweed)):([\w.-]+)@sha256:[0-9a-f]{64}")


def fetch(url, headers=None):
    request = urllib.request.Request(url, headers={"User-Agent": "kudari-update-pins", **(headers or {})})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read(), response.headers


def newest_arch():
    data, _ = fetch("https://hub.docker.com/v2/repositories/library/archlinux/tags?page_size=100&name=base-")
    tags = [tag for tag in json.loads(data)["results"] if re.fullmatch(r"base-\d{8}\.\d+\.\d+", tag["name"])]
    tag = max(tags, key=lambda tag: tag["name"])
    return f"archlinux:{tag['name']}@{tag['digest']}"


def newest_trufflehog():
    data, _ = fetch("https://api.github.com/repos/trufflesecurity/trufflehog/releases/latest")
    version = json.loads(data)["tag_name"].removeprefix("v")
    token, _ = fetch("https://ghcr.io/token?scope=repository:trufflesecurity/trufflehog:pull")
    accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json"
    request = urllib.request.Request(
        f"https://ghcr.io/v2/trufflesecurity/trufflehog/manifests/{version}",
        method="HEAD",
        headers={"Authorization": f"Bearer {json.loads(token)['token']}", "Accept": accept},
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        digest = response.headers["Docker-Content-Digest"]
    return f"ghcr.io/trufflesecurity/trufflehog:{version}@{digest}"


def newest_distribution(image, tag):
    repository = image if "/" in image else f"library/{image}"
    data, _ = fetch(f"https://hub.docker.com/v2/repositories/{repository}/tags/{tag}")
    return f"{image}:{tag}@{json.loads(data)['digest']}"


def newest_rustup():
    data, _ = fetch(f"{RUSTUP_ARCHIVE}/release-stable.toml")
    version = re.search(r"^version = '([0-9.]+)'", data.decode(), re.MULTILINE).group(1)
    program, _ = fetch(f"{RUSTUP_ARCHIVE}/archive/{version}/x86_64-unknown-linux-gnu/rustup-init")
    return version, hashlib.sha256(program).hexdigest()


def newest_conpty():
    data, _ = fetch(f"{NUGET}/index.json")
    releases = [version for version in json.loads(data)["versions"] if "-" not in version]
    version = max(releases, key=lambda version: tuple(int(part) for part in version.split(".")))
    package, _ = fetch(f"{NUGET}/{version}/microsoft.windows.console.conpty.{version}.nupkg")
    return version, hashlib.sha256(package).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="only report pins that are behind")
    arguments = parser.parse_args()

    newest = {ARCH: newest_arch(), TRUFFLEHOG: newest_trufflehog()}
    images = {match.group(0) for workflow in WORKFLOWS.glob("*.yml") for match in DISTRIBUTION.finditer(workflow.read_text())}
    for old in sorted(images):
        image, tag = DISTRIBUTION.fullmatch(old).groups()
        newest[re.compile(re.escape(old))] = newest_distribution(image, tag)
    behind = False
    for workflow in sorted(WORKFLOWS.glob("*.yml")):
        text = workflow.read_text()
        updated = text
        for pattern, pin in newest.items():
            for old in sorted(set(pattern.findall(text))):
                if old != pin:
                    behind = True
                    print(f"{workflow.name}: {old.split('@')[0]} -> {pin.split('@')[0]}")
                    updated = updated.replace(old, pin)
        if updated != text and not arguments.check:
            workflow.write_text(updated)
    text = PACKAGE.read_text()
    pinned = CONPTY.search(text)
    if pinned is None:
        sys.exit(f"update-pins: no pin of ConPTY in {PACKAGE.name}")
    version, digest = newest_conpty()
    if pinned.group(1) != version:
        behind = True
        print(f"{PACKAGE.name}: ConPTY {pinned.group(1)} -> {version}")
        if not arguments.check:
            PACKAGE.write_text(text.replace(pinned.group(0), f"$ConPtyVersion = '{version}'\n$ConPtySha256 = '{digest}'"))
    text = LINUX_PACKAGE.read_text()
    pinned = RUSTUP.search(text)
    if pinned is None:
        sys.exit(f"update-pins: no pin of rustup-init in {LINUX_PACKAGE.name}")
    version, digest = newest_rustup()
    if pinned.group(1) != version:
        behind = True
        print(f"{LINUX_PACKAGE.name}: rustup-init {pinned.group(1)} -> {version}")
        if not arguments.check:
            LINUX_PACKAGE.write_text(text.replace(pinned.group(0), f"RustupVersion={version}\nRustupSha256={digest}"))
    if not behind:
        print("All pins are current.")
    sys.exit(1 if behind and arguments.check else 0)


if __name__ == "__main__":
    main()
