#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""tools/update-pins.py takes a release only a week after it came out, never an older one than
the pin, and an image of openSUSE Tumbleweed at once. Nothing here asks the network.
tests/check.py runs this.

    tests/update_pins_test.py
"""

import datetime
import importlib.util
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NOW = datetime.datetime(2026, 12, 18, 12, tzinfo=datetime.UTC)
DAY = datetime.timedelta(days=1)

spec = importlib.util.spec_from_file_location("update_pins", ROOT / "tools" / "update-pins.py")
pins = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pins)


class Source:
    """Releases by their age in days."""

    name = "Tool"
    pin = re.compile(r"tool:([0-9.]+)")

    def __init__(self, **ages):
        self.ages = {version.strip("v").replace("_", "."): age for version, age in ages.items()}

    def versions(self):
        return list(self.ages)

    def published(self, version):
        return NOW - self.ages[version] * DAY

    def write(self, version):
        return f"tool:{version}"


def equal(what, expected, found):
    if expected != found:
        raise SystemExit(f"update_pins_test: {what}: expected {expected!r}, got {found!r}")


def renewed(text, source, wait=pins.WAIT):
    renewal = pins.Renewal(NOW, wait)
    return renewal.release("file", text, source), len(renewal.behind), len(renewal.waiting)


def releases():
    old = "use tool:1.9 and tool:1.9"
    equal("a release of a week ago", ("use tool:1.10 and tool:1.10", 1, 0), renewed(old, Source(v1_9=30, v1_10=7)))
    equal("a release of yesterday", (old, 0, 1), renewed(old, Source(v1_9=30, v1_10=1)))
    equal("one just short of a week", (old, 0, 1), renewed(old, Source(v1_9=30, v1_10=6.99)))
    equal(
        "the newest that is old enough",
        ("use tool:1.11 and tool:1.11", 1, 1),
        renewed(old, Source(v1_9=30, v1_10=20, v1_11=10, v1_12=2, v1_13=1)),
    )
    equal("1.10 after 1.9", ("tool:1.10", 1, 0), renewed("tool:1.8", Source(v1_9=30, v1_10=20)))
    equal("a release without the wait", ("tool:1.10", 1, 0), renewed("tool:1.9", Source(v1_10=1), 0 * DAY))
    equal("a pin that is the newest", ("tool:1.10", 0, 0), renewed("tool:1.10", Source(v1_9=30, v1_10=1)))
    equal("a pin newer than all", ("tool:2.0", 0, 0), renewed("tool:2.0", Source(v1_9=30, v1_10=20)))


def distributions():
    old, new = "sha256:" + "a" * 64, "sha256:" + "b" * 64

    def found(image, age, digest=new):
        pins.fetch_json = lambda url: {"digest": digest, "last_updated": (NOW - age * DAY).isoformat()}
        renewal = pins.Renewal(NOW, pins.WAIT)
        text = renewal.distributions("file", f"image: {image}@{old}")
        return text.endswith(new), len(renewal.behind), len(renewal.waiting)

    equal("an image of a week ago", (True, 1, 0), found("fedora:45", 8))
    equal("an image of yesterday", (False, 0, 1), found("ubuntu:26.04", 1))
    equal("an image of Tumbleweed of today", (True, 1, 0), found("opensuse/tumbleweed:latest", 0))
    equal("an image that is the same", (False, 0, 0), found("fedora:45", 1, old))


def trufflehog():
    """The age is that of the image, and both registries have to have the same one."""
    old, new = "sha256:" + "a" * 64, "sha256:" + "b" * 64
    pinned = f"ghcr.io/trufflesecurity/trufflehog:3.9.0@{old}"

    def found(age, digest=new):
        def fetch_json(url):
            if "token" in url:
                return {"token": ""}
            tags = {"latest": 0, "3.10.0": age, "3.10.0-amd64": age, "3.9.0": 90}
            return {
                "results": [
                    {"name": tag, "digest": new, "last_updated": (NOW - days * DAY).isoformat()}
                    for tag, days in tags.items()
                ]
            }

        pins.fetch_json = fetch_json
        pins.fetch = lambda *_: (b"", {"Docker-Content-Digest": digest})
        return pins.Renewal(NOW, pins.WAIT).release("file", pinned, pins.TruffleHog())

    equal("an image of TruffleHog", f"ghcr.io/trufflesecurity/trufflehog:3.10.0@{new}", found(8))
    equal("a young image of TruffleHog", pinned, found(1))
    try:
        found(8, old)
    except SystemExit as stop:
        equal("the reason to stop", True, "different images of TruffleHog 3.10.0" in str(stop))
    else:
        raise SystemExit("update_pins_test: two different images of one version were taken")


def betterleaks():
    """Previews do not count, the age is that of the file, and the workflow keeps its indentation."""
    old, new = "a" * 64, "b" * 64

    def text(version, digest):
        return f"{' ' * 10}BetterleaksVersion={version}\n{' ' * 10}BetterleaksSha256={digest}\n"

    def release(version, age, preview=False):
        files = (("linux_x64", new), ("linux_arm64", "c" * 64))
        return {
            "tag_name": f"v{version}",
            "prerelease": preview,
            "draft": False,
            "published_at": (NOW - 90 * DAY).isoformat(),
            "assets": [
                {
                    "name": f"betterleaks_{version}_{system}.tar.gz",
                    "digest": f"sha256:{digest}",
                    "updated_at": (NOW - age * DAY).isoformat(),
                }
                for system, digest in files
            ],
        }

    def found(age):
        pins.fetch_json = lambda _: [
            release("2.2.0-rc.1", 20, True),
            release("2.1.0", 20, True),
            release("2.0.10", age),
            release("2.0.9", 90),
        ]
        return pins.Renewal(NOW, pins.WAIT).release("file", text("2.0.9", old), pins.Betterleaks())

    equal("a release of betterleaks", text("2.0.10", new), found(8))
    equal("a young file of betterleaks", text("2.0.9", old), found(1))


def own_pins():
    """The patterns still find the pins of this repository."""
    workflows = "".join(file.read_text() for file in pins.WORKFLOWS.glob("*.yml"))
    for source, text in (
        (pins.Arch, workflows),
        (pins.TruffleHog, workflows),
        (pins.Betterleaks, workflows),
        (pins.ConPty, pins.PACKAGE.read_text()),
        (pins.Rustup, pins.LINUX_PACKAGE.read_text()),
    ):
        equal(f"a pin of {source.name}", True, bool(source.pin.search(text)))
    images = {image for image, _, _ in pins.DISTRIBUTION.findall(workflows)}
    equal("the images of the distributions", {"ubuntu", "fedora", "opensuse/tumbleweed"}, images)


releases()
distributions()
trufflehog()
betterleaks()
own_pins()
print("update_pins_test: a pin waits a week, never moves back, and Tumbleweed does not wait")
