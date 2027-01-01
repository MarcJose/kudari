#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Builds the website from README.md, docs/usage.md and ACCESSIBILITY.md.

    tools/website.py FOLDER   writes the pages into FOLDER

The look is in website/. The texts are those of the documents, so nothing has to change in two
places. A section that the documents no longer have, or a missing picture, ends the script. To look at the
result: `python3 -m http.server --directory FOLDER`. Needs markdown-it-py.
"""

import html
import posixpath
import re
import shutil
import sys
import tomllib
from pathlib import Path
from string import Template
from urllib.parse import urlsplit

from markdown_it import MarkdownIt

ROOT = Path(__file__).resolve().parent.parent
LOOK = ROOT / "website"
ADDRESS = "https://marcjose.github.io/kudari/"
REPOSITORY = "https://github.com/MarcJose/kudari"
# The pages made from a document: the file, the section or all of it, the name in the navigation,
# the document and what a search engine shows.
PAGES = (
    ("install.html", "Install", "Install", "README.md",
     "How to install Kudari on Linux, Windows and macOS, and what the first start asks."),
    ("guide.html", None, "Guide", "docs/usage.md",
     "How to use Kudari: settings, security, AI agents and scripts."),
    ("accessibility.html", None, "Accessibility", "ACCESSIBILITY.md",
     "What works in Kudari with the keyboard and screen readers, what does not yet, and how to report a barrier."),
)
# The desktops with pictures in docs/screenshots: as the start page names them, and what the pictures of
# the terminal and of the settings show.
DESKTOPS = (
    ("kde", "KDE Plasma",
     "Kudari on KDE Plasma: three tabs, the first with two terminals side by side",
     "The settings on KDE Plasma, in Kirigami"),
    ("gnome", "GNOME",
     "Kudari on GNOME: three tabs, the first with two terminals side by side",
     "The settings on GNOME, with the controls of that desktop"),
    ("cosmic", "COSMIC",
     "Kudari on COSMIC: three tabs, the first with two terminals side by side",
     "The settings on COSMIC, with the controls of that desktop"),
    ("niri", "Sway, Hyprland and niri",
     "Kudari on niri: three tabs, the first with two terminals side by side",
     "The settings on niri, in the dark and with the accent color that the desktop tells"),
    ("macos", "macOS",
     "Kudari on macOS: three tabs, the first with two terminals side by side",
     "The settings on macOS, laid out as its own settings"),
    ("windows", "Windows 11",
     "Kudari on Windows 11: PowerShell and the Command Prompt side by side",
     "The settings on Windows 11, in the style of its own settings"),
)


def slug(text):
    """The anchor that GitHub gives a heading, which the links in the documents use."""
    return re.sub(r"[^\w\- ]", "", text.strip().lower()).replace(" ", "-")


def section(text, title):
    """The part of a document below the heading `title`, up to the next one of its level."""
    found = re.search(rf"^## {re.escape(title)}\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not found:
        raise SystemExit(f"README.md has no section {title}")
    return found[1]


def target(link, source, anchors):
    """Where a link in the document `source` leads on the website: to a page that has it, else to GitHub."""
    parts = urlsplit(link)
    if parts.scheme:
        return link
    path = posixpath.normpath(posixpath.join(posixpath.dirname(source), parts.path)) if parts.path else source
    for page, _, _, document, _ in PAGES:
        if path == document and (not parts.fragment or parts.fragment in anchors[page]):
            return page + (f"#{parts.fragment}" if parts.fragment else "")
    if not (ROOT / path).exists():
        raise SystemExit(f"{source} links to {link}, which is not there")
    if parts.fragment and path.endswith(".md"):
        _, headings = parse((ROOT / path).read_text(encoding="utf-8"))
        if parts.fragment not in {anchor for _, anchor, _ in headings}:
            raise SystemExit(f"{source} links to {link}, but {path} has no such heading")
    return f"{REPOSITORY}/blob/main/{path}" + (f"#{parts.fragment}" if parts.fragment else "")


def parse(text):
    """The tokens of a text, its headings with their anchors, and those of the second level."""
    tokens = MarkdownIt("commonmark").enable("table").parse(text)
    headings = []
    for token, inline in zip(tokens, tokens[1:]):
        if token.type == "heading_open":
            name = "".join(child.content for child in inline.children)
            token.attrSet("id", slug(name))
            headings.append((int(token.tag[1]), slug(name), name))
    return tokens, headings


def render(tokens, source, anchors):
    for token in tokens:
        for child in token.children or ():
            if child.type == "link_open":
                child.attrSet("href", target(child.attrGet("href"), source, anchors))
    markdown = MarkdownIt("commonmark").enable("table")
    # Wide tables and commands scroll on a small screen: the keyboard has to reach them, and a screen
    # reader has to say what they are.
    page = (markdown.renderer.render(tokens, markdown.options, {})
            .replace("<table>", '<div class="table" role="group" aria-label="Table" tabindex="0"><table>')
            .replace("</table>", "</table></div>")
            .replace("<th>", '<th scope="col">')
            .replace("<pre>", '<pre role="group" aria-label="Commands" tabindex="0">'))
    # The name of Kudari, for the voice of a screen reader.
    page = page.replace("<em>kudari</em>", '<em lang="ja-Latn">kudari</em>')
    return re.sub(r"([\u3040-\u30ff\u4e00-\u9fff]+)", r'<span lang="ja">\1</span>', page)


def picture(name, alt, more=""):
    """A picture of docs/screenshots with its description."""
    data = (ROOT / "docs/screenshots" / f"{name}.png").read_bytes()
    width, height = (int.from_bytes(data[at:at + 4], "big") for at in (16, 20))
    return f'<img class="{name.partition("-")[0]}" src="{name}.png" alt="{alt}" width="{width}" height="{height}"{more}>'


def start(readme, anchors, version):
    """The stage and the body of the start page."""
    paragraphs = readme.split("\n## ")[0].split("\n\n")
    texts = [text for text in paragraphs if text[0] not in "#[!"]
    if len(texts) != 2 or not texts[1].startswith("The name"):
        raise SystemExit("README.md begins with other paragraphs than what Kudari is and what its name means")
    what, name = (render(parse(text)[0], "README.md", anchors) for text in texts)
    late = ' loading="lazy"'
    shots = "\n".join(picture(f"{key}-terminal", alt, late if at else "")
                      for at, (key, _, alt, _) in enumerate(DESKTOPS))
    settings = "\n".join(picture(f"{key}-settings", alt, late) for key, _, _, alt in DESKTOPS)
    choices = "\n".join(f'<label><input type="radio" name="desktop" value="{key}"{"" if at else " checked"}>{label}</label>'
                        for at, (key, label, _, _) in enumerate(DESKTOPS))
    stage = f"""<section aria-label="Kudari on each desktop">
<div class="stage">
<div class="name"><b lang="ja">下り</b>{name}</div>
<div class="window" id="window">
{shots}
</div>
</div>
<div class="choice">
<button class="key" type="button" aria-expanded="true" aria-controls="window" aria-label="F12, show the terminal" hidden>F12</button>
<fieldset>
<legend>See it on</legend>
{choices}
</fieldset>
</div>
</section>"""
    body = f"""<main id="content">
<div class="intro">
<h1>Kudari, a terminal that drops down</h1>
{what}
<p class="actions"><a href="install.html">Install Kudari {version}</a><a href="guide.html">Read the guide</a></p>
</div>
<section class="features">
<h2>What it does</h2>
{render(parse(section(readme, "What it does"))[0], "README.md", anchors)}
</section>
<section class="settings">
<h2>Its settings look at home, too</h2>
{settings}
</section>
</main>"""
    return stage, body


def build(folder):
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    documents = {}
    for page, part, _, source, _ in PAGES:
        text = (ROOT / source).read_text(encoding="utf-8")
        if part:
            # Its headings go up a level, as it is a page of its own.
            text = f"# {part}\n{re.sub('^##(#+) ', r'#\1 ', section(text, part), flags=re.M)}"
        documents[page] = parse(text)
    anchors = {page: {anchor for _, anchor, _ in headings} for page, (_, headings) in documents.items()}
    template = Template((LOOK / "page.html").read_text(encoding="utf-8"))

    def write(page, title, description, **parts):
        links = "\n".join(f'<li><a href="{other}"{" aria-current=page" if other == page else ""}>{name}</a></li>'
                          for other, _, name, _, _ in PAGES)
        (folder / page).write_text(template.substitute(
            title=html.escape(title), description=html.escape(description), pages=links, address=ADDRESS,
            canonical="" if page == "index.html" else page, repository=REPOSITORY, version=version, **parts),
            encoding="utf-8")

    folder.mkdir(parents=True, exist_ok=True)
    stage, body = start(readme, anchors, version)
    write("index.html", "Kudari, a drop-down terminal", "A terminal that slides down from the top of the screen at the "
          "press of a key, for KDE Plasma, GNOME, COSMIC, Sway, Hyprland, niri, Windows and macOS.",
          kind="start", stage=stage, body=body)
    for page, _, name, source, description in PAGES:
        tokens, headings = documents[page]
        contents = "\n".join(f'<li><a href="#{anchor}">{html.escape(title)}</a></li>'
                             for level, anchor, title in headings if level == 2)
        body = f"""<main id="content">
<nav class="contents" aria-labelledby="contents"><div>
<p id="contents">On this page</p>
<ul>
{contents}
</ul>
</div></nav>
<article>
{render(tokens, source, anchors)}
</article>
</main>"""
        write(page, f"{name} - Kudari", description, kind="document", stage="", body=body)
    for name in ("style.css", "site.js"):
        shutil.copy(LOOK / name, folder)
    shutil.copy(ROOT / "data/icons/io.github.marcjose.kudari.svg", folder / "kudari.svg")
    for key, *_ in DESKTOPS:
        for what in ("terminal", "settings"):
            shutil.copy(ROOT / "docs/screenshots" / f"{key}-{what}.png", folder)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    build(Path(sys.argv[1]))
