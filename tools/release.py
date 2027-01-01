#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Prepares a release, or checks that the version is the same everywhere.

    tools/release.py [VERSION] [--dry-run]   raise the version, write the changelog, commit
    tools/release.py --finish VERSION        tag the release once it is merged into main
    tools/release.py --check [--tag vX.Y.Z]  the version agrees everywhere (and with a tag)
    tools/release.py --notes VERSION         the changelog section of a release

Cargo.toml holds the version; CMake and the program read it from there. This tool also
writes it into Cargo.lock, the files of the other workspaces, the release lists of the metainfo, with
a link to the page of the release, the man page and the documents that name the files of the latest
release, and the section of the release into CHANGELOG.md. Without VERSION, git-cliff picks
the next one from the Conventional Commits since the last tag; the first release keeps the
version of Cargo.toml. A changelog section that exists already, written by hand, is kept
and dated.

main takes changes through pull requests only, so the release is committed on the branch
release/VERSION, made from main if the release starts there, and not pushed. Once the pull
request of that branch is merged, --finish tags the merge on main; the tag starts the
release workflow. Tags of releases cannot move, so the tag waits for the merge.

A pre-release such as 1.2.0-rc.1 takes the notes of the section of 1.2.0 if there is one,
which stays unreleased, and enters the metainfo as 1.2.0~rc.1 of the type development, as
AppStream orders versions with a tilde before the release. The documents stay at the latest release.
"""

import argparse
import datetime
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO = ROOT / "Cargo.toml"
LOCK = ROOT / "Cargo.lock"
# The lock files of the workspaces beside that of the root, which hold kudari-core too.
OTHER_LOCKS = {f"{folder}/Cargo.lock": ROOT / folder / "Cargo.lock"
               for folder in ("fuzz", "crates/cosmic", "crates/gnome", "crates/macos", "crates/winui")}
# The interfaces that are packages of their own, with a version beside that of kudari-core.
INTERFACES = ("cosmic", "gnome")
# Those of them for other systems than Linux, which have no metainfo.
APPS = ("macos",)
MANIFESTS = {name: ROOT / "crates" / name / "Cargo.toml" for name in (*INTERFACES, *APPS)}
METAINFO = ROOT / "data" / "io.github.marcjose.kudari.metainfo.xml"
INTERFACE_METAINFOS = {name: METAINFO.with_name(f"io.github.marcjose.kudari.{name}.metainfo.xml") for name in INTERFACES}
MAN = ROOT / "docs" / "man-kudari.1.docbook"
CHANGELOG = ROOT / "CHANGELOG.md"
# What users copy from, with the files or the version of the latest release.
DOCUMENTS = {name: ROOT / name for name in ("README.md", "docs/releases.md", ".github/ISSUE_TEMPLATE/bug.yml",
                                            ".github/ISSUE_TEMPLATE/accessibility.yml")}
WORKFLOWS = ROOT / ".github" / "workflows"
# The files that hold the version, which the release commits.
FILES = (CARGO, LOCK, *MANIFESTS.values(), *OTHER_LOCKS.values(), METAINFO, *INTERFACE_METAINFOS.values(), MAN,
         CHANGELOG, *DOCUMENTS.values())

SEMVER = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?$")
CARGO_VERSION = re.compile(r'^version = "([^"]+)"', re.MULTILINE)
LOCK_VERSION = re.compile(r'^name = "kudari"\nversion = "([^"]+)"', re.MULTILINE)
CORE_LOCK_VERSION = re.compile(r'^name = "kudari-core"\nversion = "([^"]+)"', re.MULTILINE)
# The crates of the root workspace that take its version, such as kudari-core and kudari-freedesktop,
# which the other lock files hold where their workspace uses them.
SHARED = tuple(sorted(
    re.search(r'^name = "([^"]+)"', manifest.read_text(), re.MULTILINE).group(1)
    for manifest in (ROOT / "crates").glob("*/Cargo.toml")
    if re.search(r"^version\.workspace = true$", manifest.read_text(), re.MULTILINE)))
SHARED_LOCK_VERSION = {crate: re.compile(rf'^name = "{re.escape(crate)}"\nversion = "([^"]+)"', re.MULTILINE)
                       for crate in SHARED}
INTERFACE_LOCK_VERSION = {name: re.compile(rf'^name = "kudari-{name}"\nversion = "([^"]+)"', re.MULTILINE)
                          for name in (*INTERFACES, *APPS)}
RELEASE = re.compile(r'<release version="([^"]+)" date="([^"]+)"(?: type="[a-z]+")?>\s*'
                     r'<url type="details">([^<]*)</url>\s*</release>')
# The page of a release, which app stores link for what is new in it.
RELEASE_PAGE = "https://github.com/MarcJose/kudari/releases/tag/v"
RELEASEINFO = re.compile(r"<releaseinfo>([^<]*)</releaseinfo>")
# As in the name of a file, such as kudari-1.2.0.tar.xz, or as the program tells it: kudari 1.2.0.
NAMED = re.compile(r"\b(kudari(?:-cosmic|-gnome)?[- ])(\d+\.\d+\.\d+)\b")
MAN_DATE = re.compile(r"<date>([^<]*)</date>")
SECTION = re.compile(r"^## \[([^\]]+)\](?: - (\S+))?$", re.MULTILINE)
# Pinned images older than this are worth renewing before a release.
IMAGE_AGE_DAYS = 30


def run(*command, capture=True):
    result = subprocess.run(command, cwd=ROOT, text=True, capture_output=capture)
    if result.returncode != 0:
        sys.exit(f"release: {' '.join(command)} failed:\n{result.stderr if capture else ''}")
    return result.stdout.strip() if capture else ""


def first(pattern, text, what):
    match = pattern.search(text)
    if not match:
        sys.exit(f"release: {what} not found")
    return match


def key(version):
    """Orders versions; a pre-release comes before its release."""
    major, minor, patch = (int(part) for part in SEMVER.match(version).groups())
    return (major, minor, patch, "-" not in version, version)


def base(version):
    """The release of a pre-release, or the version itself."""
    return version.split("-", 1)[0]


def appstream(version):
    """The version as the metainfo has it: a pre-release with a tilde."""
    return version.replace("-", "~", 1)


def state():
    """The version and date as each file has it."""
    metainfo = first(RELEASE, METAINFO.read_text(), "a release in the metainfo")
    others = {name: first(RELEASE, file.read_text(), f"a release in the metainfo of kudari-{name}")
              for name, file in INTERFACE_METAINFOS.items()}
    man = MAN.read_text()
    section = SECTION.search(CHANGELOG.read_text())
    return {
        "Cargo.toml": first(CARGO_VERSION, CARGO.read_text(), "the version in Cargo.toml").group(1),
        "Cargo.lock": first(LOCK_VERSION, LOCK.read_text(), "kudari in Cargo.lock").group(1),
        **{name: first(CORE_LOCK_VERSION, lock.read_text(), f"kudari-core in {name}").group(1)
           for name, lock in OTHER_LOCKS.items()},
        **{f"{crate} in {name}": found.group(1)
           for name, lock in OTHER_LOCKS.items() for crate in SHARED if crate != "kudari-core"
           if (found := SHARED_LOCK_VERSION[crate].search(lock.read_text()))},
        **{f"crates/{name}/Cargo.toml": first(CARGO_VERSION, manifest.read_text(),
                                              f"the version in crates/{name}/Cargo.toml").group(1)
           for name, manifest in MANIFESTS.items()},
        **{f"kudari-{name} in its Cargo.lock": first(pattern, OTHER_LOCKS[f"crates/{name}/Cargo.lock"].read_text(),
                                                     f"kudari-{name} in Cargo.lock").group(1)
           for name, pattern in INTERFACE_LOCK_VERSION.items()},
        "metainfo": metainfo.group(1).replace("~", "-", 1),
        **{f"metainfo of kudari-{name}": other.group(1).replace("~", "-", 1) for name, other in others.items()},
        **{f"same release of kudari-{name}": other.groups() == metainfo.groups() for name, other in others.items()},
        "man page": first(RELEASEINFO, man, "<releaseinfo> in the man page").group(1),
        "changelog": section.group(1) if section else None,
        "metainfo date": metainfo.group(2),
        "metainfo page": metainfo.group(3),
        "man page date": first(MAN_DATE, man, "<date> in the man page").group(1),
        "changelog date": section.group(2) if section else None,
    }


def check(tag=None):
    """Returns the problems; with a tag, also those that keep it from being released."""
    found = state()
    version = found["Cargo.toml"]
    problems = []
    if not SEMVER.match(version):
        problems.append(f"{version} in Cargo.toml is no Semantic Version")
    # A pre-release may stand under the unreleased section of its release.
    borrowed = version != base(version) and found["changelog"] == base(version) and found["changelog date"] == "unreleased"
    interfaces = [file for name in (*INTERFACES, *APPS)
                  for file in (f"crates/{name}/Cargo.toml", f"kudari-{name} in its Cargo.lock",
                               f"metainfo of kudari-{name}") if name in INTERFACES or "metainfo" not in file]
    shared = [name for name in found if any(name == f"{crate} in {lock}" for crate in SHARED for lock in OTHER_LOCKS)]
    for name in ("Cargo.lock", *OTHER_LOCKS, *shared, *interfaces, "metainfo", "man page", "changelog"):
        if found[name] != version and not (name == "changelog" and borrowed):
            problems.append(f"the {name} has version {found[name]}, Cargo.toml {version}")
    for name, document in DOCUMENTS.items():
        named = {match.group(2) for match in NAMED.finditer(document.read_text())}
        # A pre-release leaves them at the latest release, whichever that is.
        if len(named) != 1 or (version == base(version) and named != {version}):
            problems.append(f"{name} names version {', '.join(sorted(named)) or 'none'}, Cargo.toml {version}")
    if found["metainfo page"] != RELEASE_PAGE + version:
        problems.append(f"the metainfo links {found['metainfo page']} for version {version}")
    for name in INTERFACES:
        if not found[f"same release of kudari-{name}"]:
            problems.append(f"the metainfo of kudari-{name} has another date or page for the release than the metainfo")
    if found["man page date"] != found["metainfo date"]:
        problems.append(f"the man page is dated {found['man page date']}, the metainfo {found['metainfo date']}")
    dated = found["changelog date"] not in (None, "unreleased")
    if dated and found["changelog date"] != found["metainfo date"]:
        problems.append(f"the changelog is dated {found['changelog date']}, the metainfo {found['metainfo date']}")
    if tag is not None:
        if tag != f"v{version}":
            problems.append(f"the tag {tag} does not name version {version}")
        if not dated and not borrowed:
            problems.append(f"the changelog section of {version} has no date")
    return problems


def notes(version):
    """The body of the changelog section of a version; for a pre-release without one, that
    of its release."""
    text = CHANGELOG.read_text()
    sections = list(SECTION.finditer(text))
    for wanted in dict.fromkeys((version, base(version))):
        for index, section in enumerate(sections):
            if section.group(1) == wanted:
                end = sections[index + 1].start() if index + 1 < len(sections) else len(text)
                return text[section.end():end].strip() + "\n"
    sys.exit(f"release: CHANGELOG.md has no section for {version}")


def next_version(current, tags):
    if f"v{current}" not in tags:
        return current
    bumped = run("git", "cliff", "--bumped-version").removeprefix("v")
    if bumped == current:
        sys.exit("release: no commit since the last release would go into the changelog")
    return bumped


def changelog_section(version, date):
    text = CHANGELOG.read_text()
    if version != base(version) and any(s.group(1) == base(version) for s in SECTION.finditer(text)):
        return text
    existing = next((s for s in SECTION.finditer(text) if s.group(1) == version), None)
    if existing:
        return text[: existing.start()] + f"## [{version}] - {date}" + text[existing.end():]
    generated = run("git", "cliff", "--unreleased", "--tag", f"v{version}", "--strip", "all")
    generated = SECTION.sub(f"## [{version}] - {date}", generated, count=1)
    if not SECTION.search(generated):
        generated = f"## [{version}] - {date}\n\nNo changes worth noting."
    position = SECTION.search(text)
    position = position.start() if position else len(text)
    return text[:position] + generated.strip() + "\n\n" + text[position:]


def write(version, date):
    CARGO.write_text(CARGO_VERSION.sub(f'version = "{version}"', CARGO.read_text(), count=1))
    run("cargo", "update", "--workspace", "--offline", "--quiet")
    # In the other lock files, the crates of this workspace are path dependencies without a checksum,
    # so only their version changes; cargo would need the crates of those workspaces, often not downloaded.
    for lock in OTHER_LOCKS.values():
        text = lock.read_text()
        for crate in SHARED:
            text = SHARED_LOCK_VERSION[crate].sub(f'name = "{crate}"\nversion = "{version}"', text, count=1)
        lock.write_text(text)
    for name, manifest in MANIFESTS.items():
        manifest.write_text(CARGO_VERSION.sub(f'version = "{version}"', manifest.read_text(), count=1))
        lock = OTHER_LOCKS[f"crates/{name}/Cargo.lock"]
        own = f'name = "kudari-{name}"\nversion = "{version}"'
        lock.write_text(INTERFACE_LOCK_VERSION[name].sub(own, lock.read_text(), count=1))

    for file in (METAINFO, *INTERFACE_METAINFOS.values()):
        file.write_text(with_release(file.read_text(), version, date))

    man = RELEASEINFO.sub(f"<releaseinfo>{version}</releaseinfo>", MAN.read_text(), count=1)
    MAN.write_text(MAN_DATE.sub(f"<date>{date}</date>", man, count=1))

    if version == base(version):
        for document in DOCUMENTS.values():
            document.write_text(NAMED.sub(rf"\g<1>{version}", document.read_text()))

    CHANGELOG.write_text(changelog_section(version, date))


def with_release(metainfo, version, date):
    """The metainfo with this release on top of its list."""
    top = first(RELEASE, metainfo, "a release in the metainfo")
    kind = ' type="development"' if version != base(version) else ""
    indent = metainfo[: top.start()].rsplit("\n", 1)[1]
    entry = (f'<release version="{appstream(version)}" date="{date}"{kind}>\n'
             f'{indent}  <url type="details">{RELEASE_PAGE}{version}</url>\n'
             f"{indent}</release>")
    # The entry of the release itself, before it is out, makes way for a pre-release.
    if top.group(1) in (appstream(version), base(version)):
        return metainfo[: top.start()] + entry + metainfo[top.end():]
    return metainfo[: top.start()] + f"{entry}\n{indent}" + metainfo[top.start():]


def warn_about_images():
    today = datetime.date.today()
    for workflow in sorted(WORKFLOWS.glob("*.yml")):
        for stamp in sorted(set(re.findall(r"archlinux:base-(\d{8})", workflow.read_text()))):
            age = (today - datetime.datetime.strptime(stamp, "%Y%m%d").date()).days
            if age > IMAGE_AGE_DAYS:
                print(f"note: {workflow.name} pins an Arch image {age} days old; tools/update-pins.py renews it")


def release(requested, dry_run):
    if not dry_run and run("git", "status", "--porcelain"):
        sys.exit("release: commit or stash the changes first")
    problems = check()
    if problems:
        sys.exit("release: the version disagrees before the release:\n  " + "\n  ".join(problems))
    current = state()["Cargo.toml"]
    tags = set(run("git", "tag", "--list", "v*").split())
    version = requested or next_version(current, tags)
    if not SEMVER.match(version):
        sys.exit(f"release: {version} is no Semantic Version such as 1.2.3")
    if f"v{version}" in tags:
        sys.exit(f"release: the tag v{version} exists already")
    released = [tag[1:] for tag in tags if SEMVER.match(tag[1:])]
    # Before the release of the version in Cargo.toml, its pre-releases may come.
    unreleased = base(version) == current and f"v{current}" not in tags
    if (key(version) < key(current) and not unreleased) or any(key(version) <= key(old) for old in released):
        sys.exit(f"release: {version} is not newer than {current} and the released versions")
    branch = run("git", "branch", "--show-current")
    if branch not in ("main", f"release/{version}"):
        print(f"note: releasing from {branch or 'a detached HEAD'}, not main")
    date = datetime.datetime.now(datetime.UTC).date().isoformat()

    if dry_run:
        print(f"Would release {version} on {date}.")
        return
    if branch == "main":
        branch = f"release/{version}"
        run("git", "switch", "--quiet", "--create", branch)
    write(version, date)
    problems = check(f"v{version}")
    if problems:
        sys.exit("release: the files disagree after the update:\n  " + "\n  ".join(problems))
    files = [str(path.relative_to(ROOT)) for path in FILES]
    run("git", "add", *files)
    run("git", "commit", "--quiet", "--signoff", "-m", f"chore(release): {version}", capture=False)
    print(f"Committed {version} on {branch or 'a detached HEAD'}. Look over the commit, then:")
    print(f"    git push origin {branch or 'HEAD'}")
    print(f"    gh pr create --base main --title 'chore(release): {version}'")
    print(f"and once the pull request is merged, on main: tools/release.py --finish {version}")
    warn_about_images()


def finish(version):
    """Tags the merged release on main, as the commit there is the one that is published."""
    tag = f"v{version}"
    if run("git", "branch", "--show-current") != "main":
        sys.exit("release: switch to main first, where the release is merged")
    if run("git", "status", "--porcelain"):
        sys.exit("release: commit or stash the changes first")
    run("git", "fetch", "--quiet", "--tags", "origin", "main")
    if run("git", "rev-parse", "HEAD") != run("git", "rev-parse", "origin/main"):
        sys.exit("release: main differs from origin/main; pull it first, so the tag names what is published")
    if tag in run("git", "tag", "--list", "v*").split():
        sys.exit(f"release: the tag {tag} exists already")
    problems = check(tag)
    if problems:
        sys.exit(f"release: main is not at {version}:\n  " + "\n  ".join(problems))
    # Verbatim, or Git would take the headings of the notes for comments and drop them.
    message = f"Kudari {version}\n\n{notes(version)}"
    run("git", "tag", "--annotate", "--cleanup=verbatim", tag, "-m", message)
    print(f"Tagged {tag} on main. Publish it with:")
    print(f"    git push origin {tag}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("version", nargs="?", help="the version to release, such as 1.2.0")
    parser.add_argument("--dry-run", action="store_true", help="only say which version would be released")
    parser.add_argument("--check", action="store_true", help="check that the version agrees everywhere")
    parser.add_argument("--tag", help="with --check: the tag being released")
    parser.add_argument("--notes", metavar="VERSION", help="print the changelog section of VERSION")
    parser.add_argument("--finish", metavar="VERSION", help="tag VERSION once its pull request is merged")
    arguments = parser.parse_args()
    if arguments.check:
        problems = check(arguments.tag)
        for problem in problems:
            print(f"version: {problem}", file=sys.stderr)
        sys.exit(1 if problems else 0)
    if arguments.notes:
        sys.stdout.write(notes(arguments.notes))
        return
    if arguments.finish:
        finish(arguments.finish)
        return
    release(arguments.version, arguments.dry_run)


if __name__ == "__main__":
    main()
