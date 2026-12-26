#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""The website that tools/website.py builds loads nothing from other servers, its links lead to
pages and headings that are there, and a screen reader gets a name for each picture. Nothing
here asks the network. tests/check.py runs this.

    tests/website_test.py
"""

import importlib.util
import re
import tempfile
import tomllib
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent.parent

spec = importlib.util.spec_from_file_location("website", ROOT / "tools" / "website.py")
website = importlib.util.module_from_spec(spec)
spec.loader.exec_module(website)


class Page(HTMLParser):
    """What a page links to, loads and shows."""

    def __init__(self, path):
        super().__init__()
        self.links, self.loads, self.ids, self.levels, self.pictures = [], [], [], [], []
        self.text = path.read_text(encoding="utf-8")
        self.feed(self.text)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.append(attrs["id"])
        if tag == "a":
            self.links.append(attrs["href"])
        elif tag == "link" and attrs["rel"] != "canonical":
            self.loads.append(attrs["href"])
        elif "src" in attrs:
            self.loads.append(attrs["src"])
        if tag == "img":
            self.pictures.append((attrs["src"], attrs.get("alt")))
        if re.fullmatch("h[1-6]", tag):
            self.levels.append(int(tag[1]))


def problems(folder):
    pages = {path.name: Page(path) for path in sorted(folder.glob("*.html"))}
    found = []
    for name, page in pages.items():
        for load in page.loads:
            if urlsplit(load).netloc or urlsplit(load).scheme or not (folder / load).is_file():
                found.append(f"{name} loads {load}")
        for link in page.links:
            parts = urlsplit(link)
            if parts.scheme:
                continue
            other = pages.get({"": name, "./": "index.html"}.get(parts.path, parts.path))
            if other is None or parts.fragment and parts.fragment not in other.ids:
                found.append(f"{name} links to {link}")
        found += [f"{name} has {anchor} twice" for anchor in set(page.ids) if page.ids.count(anchor) > 1]
        found += [f"{name} shows {picture} without a name" for picture, alt in page.pictures
                  if not alt and picture != "kudari.svg"]
        if page.levels.count(1) != 1:
            found.append(f"{name} has {page.levels.count(1)} headings of the first level")
    style = (folder / "style.css").read_text(encoding="utf-8")
    if re.search(r"url\(|@import", style):
        found.append("style.css loads something")
    # The choice of a desktop shows its pictures through a rule for each.
    found += [f"style.css does not show {key}" for key, _ in website.DESKTOPS
              if f'[value="{key}"]:checked) img.{key}' not in style]
    return found, pages


def test_the_pages():
    with tempfile.TemporaryDirectory() as temporary:
        folder = Path(temporary)
        website.build(folder)
        found, pages = problems(folder)
        assert not found, "\n".join(found)
        assert set(pages) == {"index.html", "install.html", "guide.html", "accessibility.html"}, set(pages)
        version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
        assert f"Install Kudari {version}<" in pages["index.html"].text


def test_links_of_the_documents():
    anchors = {"install.html": {"from-source"}, "guide.html": {"security"}, "accessibility.html": set()}
    main = f"{website.REPOSITORY}/blob/main"
    for link, source, wanted in (
        ("docs/usage.md#security", "README.md", "guide.html#security"),
        ("../ACCESSIBILITY.md", "docs/usage.md", "accessibility.html"),
        ("releases.md", "docs/usage.md", f"{main}/docs/releases.md"),
        ("#from-source", "README.md", "install.html#from-source"),
        # A section of README.md that is on no page of its own.
        ("#why", "README.md", f"{main}/README.md#why"),
        ("https://example.org/a", "README.md", "https://example.org/a"),
    ):
        got = website.target(link, source, anchors)
        assert got == wanted, f"{link} in {source}: {got}"
    for link in ("docs/gone.md", "docs/usage.md#gone", "#gone"):
        try:
            website.target(link, "README.md", anchors)
        except SystemExit:
            continue
        raise AssertionError(f"the link {link} went through, which leads nowhere")


if __name__ == "__main__":
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            test()
            print(f"{name}: ok")
