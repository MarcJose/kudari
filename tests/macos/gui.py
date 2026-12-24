#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""End-to-end test of the interface for macOS, on a Mac with a screen.

    cargo build --manifest-path crates/macos/Cargo.toml
    tests/macos/gui.py [path/to/kudari-macos [part]...]

It uses the real keyboard and mouse, so leave both alone meanwhile. It finds everything as a screen
reader does, through hands.m. macOS has to allow the program that starts it to control the computer,
in the system settings under Privacy & Security, Accessibility. The settings of the user stay as
they are. With KUDARI_GUI_KEEP set to a directory, the pictures and logs stay there after the test.

Needs the command line tools of Xcode.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import traceback
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CONTROL, SHIFT, RETURN, ESCAPE, BACKSPACE, F12, COMMA = 59, 56, 36, 53, 51, 111, 43
COMMAND, OPTION, LEFT, RIGHT, F5 = 55, 58, 123, 124, 96
# Where the keys are, on an American keyboard.
KEYS = dict(zip("asdfhgzxcv", range(10)), b=11, q=12, w=13, e=14, r=15, y=16, t=17, o=31, u=32, i=34, p=35,
            l=37, j=38, k=40, n=45, m=46, **{" ": 49, "1": 18, "2": 19, "8": 28, "9": 25, ".": 47})
COMMANDS = {
    "out": "echo first; echo second",
    "many": "seq 200",
    "place": 'echo "$PWD" "$LANG" > "$HOME/place"',
    "size": 'stty size > "$HOME/size"',
    "parent": 'ps -o comm= -p "$PPID" > "$HOME/parent"',
}
KEEP = os.environ.get("KUDARI_GUI_KEEP")


class Element:
    """Something that a screen reader finds."""

    def __init__(self, line):
        found = json.loads(line)
        self.path, self.role, self.subrole = found["path"], found["role"], found["subrole"]
        self.name, self.value, self.actions = found["name"], found["value"], found["actions"]
        self.focused, self.enabled = bool(found["focused"]), bool(found["enabled"])
        self.x, self.y, self.width, self.height = found["place"]

    def __str__(self):
        text = f"{'  ' * self.path.count('/')}{self.role} {self.subrole} {self.name!r} {self.value!r}"
        return f"{text} {self.x:.0f},{self.y:.0f} {self.width:.0f}x{self.height:.0f}{' focused' if self.focused else ''}"

    def middle(self):
        return self.x + self.width / 2, self.y + self.height / 2


class Test:
    """Kudari with a home of its own, and what was checked."""

    def __init__(self, binary, hands, part):
        self.binary, self.hands, self.part = binary, hands, part
        self.work = Path(tempfile.mkdtemp()).resolve()
        self.home = self.work / "home"
        self.settings = self.home / "Library/Application Support/Kudari/kudari.ini"
        self.checks, self.failed, self.kudari = 0, 0, None
        (self.home / "bin").mkdir(parents=True)
        for name, command in COMMANDS.items():
            program = self.home / "bin" / name
            program.write_text(f"#!/bin/sh\n{command}\n", encoding="utf-8")
            program.chmod(0o755)
        (self.home / ".shrc").write_text("PS1='$ '\n", encoding="utf-8")

    # Kudari.

    def start(self, settings=None, finder=False):
        """Starts it as on any day but the first with some `settings`, or for the first time. As the
        `finder` does it, it begins in `/` and hears of no language."""
        if settings is not None:
            self.settings.parent.mkdir(parents=True, exist_ok=True)
            usual = "[Dialogs]\nFirstRun=false\n[Behavior]\nOpenAfterStart=true\n[Terminal]\nCommand=/bin/sh\n"
            self.settings.write_text(usual + settings, encoding="utf-8")
        variables = dict(os.environ, HOME=str(self.home), CFFIXED_USER_HOME=str(self.home), SHELL="/bin/sh",
                         ENV=str(self.home / ".shrc"), PATH=f"{self.home}/bin:{os.environ['PATH']}", LANG="en_US.UTF-8")
        if finder:
            variables = {name: value for name, value in variables.items() if name != "LANG" and not name.startswith("LC_")}
        with open(self.work / "kudari.log", "ab") as log:
            # pylint: disable-next=consider-using-with
            self.kudari = subprocess.Popen([self.binary], stdout=log, stderr=log, stdin=subprocess.DEVNULL,
                                           env=variables, cwd="/" if finder else self.home)

    def opens(self, settings="", finder=False):
        self.start(settings, finder)
        if not self.wait(lambda: self.terminal().endswith("$"), 30):
            self.processes()
            raise RuntimeError(f"Kudari does not open: {self.terminal()!r}")
        # The window shows a moment before it has the keyboard.
        if not self.wait(lambda: any(terminal.focused for terminal in self.terminals())):
            raise RuntimeError("Kudari does not get the keyboard")

    def processes(self):
        """Notes what Kudari and its shells are doing: whether a shell is stopped, or Kudari waits for it."""
        with open(self.work / "processes.log", "w", encoding="utf-8") as log:
            listed = subprocess.run(["ps", "-axo", "pid=,ppid=,pgid=,tpgid=,stat=,wchan=,etime=,command="],
                                    capture_output=True, text=True, timeout=30, check=False).stdout.splitlines()
            shells = [line for line in listed if line.split()[1] == str(self.kudari.pid)]
            print(*shells or ["Kudari has no shell"], sep="\n", file=log, flush=True)
            for process in (self.kudari.pid, *(line.split()[0] for line in shells)):
                subprocess.run(["sample", str(process), "1", "-mayDie"], stdout=log, stderr=log, timeout=60, check=False)

    def stop(self):
        if self.kudari and self.kudari.poll() is None:
            self.kudari.terminate()
            try:
                self.kudari.wait(5)
            except subprocess.TimeoutExpired:
                self.kudari.kill()
                self.kudari.wait()
        if KEEP:
            folder = Path(KEEP) / self.part
            folder.mkdir(parents=True, exist_ok=True)
            for file in (*self.work.glob("*.png"), *self.work.glob("*.log")):
                shutil.copy(file, folder)
        shutil.rmtree(self.work, ignore_errors=True)

    # Hands and eyes.

    def hand(self, *words):
        return subprocess.run([self.hands, *map(str, words)], capture_output=True, text=True, timeout=30, check=False)

    def keys(self, *codes):
        self.hand("key", *codes)

    def type(self, text):
        for letter in text:
            self.keys(KEYS[letter])

    def click(self, element, right=False):
        self.hand("rclick" if right else "click", *element.middle())

    def press(self, role, name):
        """Does what an element does, as a screen reader has it done."""
        def done():
            element = self.find(role, name)
            return element and self.hand("press", self.kudari.pid, element.path, element.name).returncode == 0
        if not self.wait(done):
            raise RuntimeError(f"there is no {role} {name}")

    def tree(self):
        return [Element(line) for line in self.hand("tree", self.kudari.pid).stdout.splitlines()]

    def every(self, role, name=None):
        return [element for element in self.tree() if element.role == f"AX{role}" and name in (None, element.name)]

    def find(self, role, name=None):
        return next(iter(self.every(role, name)), None)

    def terminals(self):
        return [element for element in self.every("TextArea") if element.value is not None]

    def terminal(self):
        """The text of the terminal with the keyboard."""
        found = self.terminals()
        front = next((element for element in found if element.focused), found[0] if len(found) == 1 else None)
        return front.value.rstrip() if front else ""

    def tabs(self):
        return [element for element in self.every("RadioButton") if element.subrole == "AXTabButton"]

    def windows(self):
        """The places of its windows on the screen, without the icon in the menu bar."""
        found = json.loads(self.hand("windows", self.kudari.pid).stdout or "[]")
        return [window for window in found if window[3] > 60]

    def setting(self, name):
        lines = self.settings.read_text(encoding="utf-8").splitlines() if self.settings.exists() else []
        return next((line.partition("=")[2] for line in lines if line.partition("=")[0] == name), None)

    def run(self, command):
        self.wait(lambda: self.terminal().endswith("$"))
        self.type(command)
        self.wait(lambda: self.terminal().endswith(f"$ {command}"))
        self.keys(RETURN)

    def names_all(self, where):
        """Checks that a screen reader can tell what everything is, and finds nothing twice."""
        found = [element for element in self.tree() if element.role == "AXUnknown"
                 or element.role == "AXTextField" and not element.name]
        self.check(f"a screen reader knows everything in {where} {' '.join(map(str, found))}".rstrip(), not found)

    # What the checks are made of.

    def wait(self, condition, seconds=10.0):
        end = time.monotonic() + seconds
        while True:
            result = condition()
            if result or time.monotonic() > end:
                return result
            time.sleep(0.05)

    def picture(self, name, element=None):
        """Takes a picture of the screen, or only of an `element`."""
        part = ["-R", f"{element.x},{element.y},{element.width},{element.height}"] if element else []
        subprocess.run(["screencapture", "-x", *part, self.work / f"{name}.png"], check=False, stderr=subprocess.DEVNULL)

    def check(self, name, passed):
        self.checks += 1
        if not passed:
            self.failed += 1
            self.picture(f"failed-{self.failed}")
            listing = "\n".join(map(str, self.tree()))
            (self.work / f"failed-{self.failed}.log").write_text(listing, encoding="utf-8")
        print(f"{'ok   ' if passed else 'FAIL '} {name}", flush=True)
        return passed

    def becomes(self, name, condition, seconds=10.0):
        result = self.wait(condition, seconds)
        self.check(name, bool(result))
        return result


def terminals(test):
    """Output, tabs and split terminals."""
    test.opens()
    test.run("out")
    test.becomes("a command runs", lambda: "first\nsecond\n" in test.terminal())
    test.type("xy")
    test.becomes("the keys arrive", lambda: test.terminal().endswith("$ xy"))
    test.keys(BACKSPACE)
    test.keys(BACKSPACE)
    test.becomes("letters go", lambda: test.terminal().endswith("$"))
    test.run("many")
    test.becomes("output scrolls", lambda: test.terminal().endswith("200\n$"))
    test.click(test.find("Button", "New Session"))
    test.becomes("a click opens a tab", lambda: len(test.tabs()) == 2)
    test.becomes("the new tab is in front", lambda: [bool(tab.value) for tab in test.tabs()] == [False, True])
    test.becomes("its terminal is empty", lambda: test.terminal() == "$")
    test.click(test.tabs()[0])
    test.becomes("a click brings the first tab back", lambda: test.terminal().endswith("200\n$"))
    def in_front():
        return [bool(tab.value) for tab in test.tabs()].index(True) + 1
    test.keys(COMMAND, KEYS["2"])
    test.becomes("Command with a digit goes to a tab", lambda: in_front() == 2)
    test.keys(COMMAND, SHIFT, LEFT)
    test.becomes("the arrows go to the one before", lambda: in_front() == 1)
    test.keys(COMMAND, KEYS["j"])
    test.keys(KEYS["x"])
    test.becomes("Command types nothing without a shortcut", lambda: test.terminal().endswith("$ x"))
    test.keys(BACKSPACE)
    test.keys(COMMAND, KEYS["t"])
    test.becomes("the keys open a tab", lambda: len(test.tabs()) == 3)
    test.keys(CONTROL, OPTION, KEYS["s"])
    name = test.becomes("Control and Option rename a tab", lambda: test.find("TextField"))
    if name:
        test.keys(ESCAPE)
        test.wait(lambda: not test.find("TextField"))
    test.run("exit")
    test.becomes("a tab goes with its shell", lambda: len(test.tabs()) == 2)

    def size():
        (test.home / "size").unlink(missing_ok=True)
        test.run("size")
        return test.wait(lambda: (test.home / "size").exists() and (test.home / "size").read_text("utf-8").split())
    before = size()
    test.keys(COMMAND, KEYS["d"])
    test.becomes("the keys split the terminal", lambda: len(test.terminals()) == 2)
    after = size()
    test.check(f"the new terminal has half of the width: {before} {after}",
               before and after and after[0] == before[0] and 0.45 < int(after[1]) / int(before[1]) <= 0.5)
    test.keys(COMMAND, KEYS["w"])
    test.becomes("the keys close it", lambda: len(test.terminals()) == 1)
    test.keys(CONTROL, SHIFT, KEYS["8"])
    test.becomes("a sign that takes Shift splits as well", lambda: len(test.terminals()) == 2)
    test.run("exit")
    test.becomes("the other one has all of it again", lambda: len(test.terminals()) == 1)


def letters(test):
    """That every letter arrives, right after the start and after each shortcut, and that a `.keytab`
    file changes the keys it names."""
    tables = test.settings.parent / "keytabs"
    tables.mkdir(parents=True)
    (tables / "mine.keytab").write_text('key F5 : "KEYTAB"\n', encoding="utf-8")
    test.opens("KeyBindings=mine\n")
    test.keys(F5)
    test.becomes("a key of a .keytab file types what it says", lambda: test.terminal().endswith("$ KEYTAB"))
    for _ in "KEYTAB":
        test.keys(BACKSPACE)
    test.becomes("and goes again", lambda: test.terminal().endswith("$"))

    def typed():
        test.type("omxm")
        test.wait(lambda: test.terminal().endswith("omxm"), 2)
        line = (test.terminal().splitlines() or [""])[-1]
        for _ in range(6):
            test.keys(BACKSPACE)
        test.wait(lambda: test.terminal().endswith("$"), 2)
        return line
    chords = {
        "the start": (),
        "a tab by its number": (COMMAND, KEYS["1"]),
        "a key without a shortcut": (COMMAND, KEYS["j"]),
        "a new tab": (COMMAND, KEYS["t"]),
        "the tab before": (COMMAND, SHIFT, LEFT),
        "a name for the tab": (CONTROL, OPTION, KEYS["s"]),
        "leaving it": (ESCAPE,),
        "a split": (COMMAND, KEYS["d"]),
        "closing it": (COMMAND, KEYS["w"]),
        "a split by a sign": (CONTROL, SHIFT, KEYS["8"]),
        "closing that": (COMMAND, KEYS["w"]),
        "the search": (COMMAND, KEYS["f"]),
        "leaving that": (ESCAPE,),
    }
    for name, chord in chords.items():
        if chord:
            test.keys(*chord)
            time.sleep(0.5)
        # These two have a field with the keyboard.
        if name not in ("a name for the tab", "the search"):
            line = typed()
            test.check(f"every letter arrives after {name}: {line}", line == "$ omxm")


def search(test):
    """The search, and the keyboard after it."""
    test.opens()
    test.run("many")
    test.wait(lambda: test.terminal().endswith("200\n$"))
    test.keys(COMMAND, KEYS["f"])
    field = test.becomes("the keys open the search", lambda: test.find("TextField", "Find…"))
    test.becomes("it has the keyboard", lambda: test.find("TextField", "Find…").focused)
    test.check("the terminal has it no longer", field and not any(terminal.focused for terminal in test.terminals()))
    test.type("19")
    test.becomes("it takes the keys", lambda: test.find("TextField", "Find…").value == "19")
    test.picture("search")
    test.names_all("the search")
    for letter in "acvv":
        test.keys(COMMAND, KEYS[letter])
    test.becomes("it copies and pastes its own text", lambda: test.find("TextField", "Find…").value == "1919")
    test.check("the terminal gets nothing of it", test.terminal().endswith("200\n$"))
    test.keys(ESCAPE)
    test.becomes("Escape closes it", lambda: not test.find("TextField", "Find…"))
    test.keys(COMMAND, KEYS["v"])
    test.becomes("the terminal pastes", lambda: test.terminal().endswith("$ 19"))
    test.keys(BACKSPACE)
    test.keys(BACKSPACE)
    test.run("out")
    test.becomes("the keys go to the terminal again", lambda: "second" in test.terminal())


def dragging(test):
    """What the mouse carries: selected text."""
    test.opens("DragNeedsCtrl=false\n")
    test.run("out")
    test.wait(lambda: test.terminal().endswith("second\n$"))
    place = test.terminals()[0]
    line = place.y + 21
    test.hand("drag", place.x + 4, line, place.x + 60, line)
    # A press right after that counts as a double click.
    time.sleep(1)
    test.picture("selected")
    test.hand("drag", place.x + 16, line, *place.middle())
    test.becomes("selected text goes where the mouse drops it", lambda: test.terminal().endswith("$ first"))


def window(test):
    """The window comes and goes with the key from anywhere, and its edge changes the height."""
    test.opens()
    test.becomes("the window is on the screen", test.windows)
    test.keys(F12)
    test.becomes("the key hides the window", lambda: not test.windows())
    test.keys(F12)
    test.becomes("the key shows it", test.windows)
    test.run("out")
    test.becomes("it has the keyboard at once", lambda: "second" in test.terminal())
    # It slides, and is in its place after that.
    time.sleep(0.5)
    x, y, width, height = test.windows()[0][:4]
    test.hand("drag", x + width / 2, y + height - 2, x + width / 2, y + height + 98)
    test.becomes("the lower edge changes the height", lambda: test.windows()[0][3] > height + 60)
    test.becomes("the settings keep it", lambda: test.setting("Height") not in (None, "50"))


def menus(test):
    """The menu of the window, what it opens, and the keyboard after it."""
    test.opens()
    test.names_all("the window")
    test.click(test.find("Button", "Open Menu"))
    test.becomes("a click opens the menu", lambda: test.find("MenuItem", "About Kudari"))
    test.picture("menu")
    test.keys(ESCAPE)
    test.becomes("Escape closes the menu", lambda: not test.find("MenuItem", "About Kudari"))
    test.click(test.find("Button", "Open Menu"))
    test.press("MenuItem", "About Kudari")
    test.becomes("the menu opens the dialog about Kudari", lambda: test.find("Sheet"))
    test.picture("about")
    test.keys(ESCAPE)
    test.becomes("Escape closes the dialog", lambda: not test.find("Sheet"))
    test.run("out")
    test.becomes("the keys go to the terminal again", lambda: "second" in test.terminal())
    test.click(test.terminals()[0], right=True)
    test.becomes("the right button opens the menu of the terminal", lambda: test.find("MenuItem", "Paste"))
    test.keys(ESCAPE)
    test.becomes("Escape closes it", lambda: not test.find("MenuItem", "Paste"))
    test.click(test.find("Button", "New Session With"))
    test.press("MenuItem", "Bash")
    test.becomes("the menu for new sessions opens a tab with another shell", lambda: len(test.tabs()) == 2)
    test.wait(lambda: test.terminal().endswith("$"))
    test.run("parent")
    shell = test.home / "parent"
    test.becomes("the shell in it is the one of the menu", lambda: shell.exists() and shell.read_text().strip().endswith("bash"))


def settings(test):
    """The window with the settings, and that they work at once."""
    test.opens()
    test.keys(COMMAND, COMMA)
    test.becomes("the keys open the settings", lambda: len(test.every("Window")) == 2)
    test.picture("settings")
    test.names_all("the settings")
    (test.work / "settings.log").write_text("\n".join(map(str, test.tree())), encoding="utf-8")
    test.keys(ESCAPE)
    test.becomes("Escape closes them", lambda: len(test.every("Window")) == 1)
    test.run("out")
    test.becomes("the terminal has the keyboard again", lambda: "second" in test.terminal())


def scripts(test):
    """What scripts do on Linux over D-Bus: they need no access of an agent, but one for commands."""
    def call(*words):
        ran = subprocess.run([test.binary, "call", *words], capture_output=True, text=True, timeout=30, check=False)
        return ran.returncode, (ran.stdout or ran.stderr).strip()

    test.opens()
    code, session = call("addSession")
    test.check("a script opens a session", code == 0 and session.isdigit() and session in call("sessionIdList")[1].split(","))
    call("setTabTitle", session, "two words")
    test.check("a script names a tab", call("tabTitle", session) == (0, "two words"))
    test.becomes("the window shows what the script did", lambda: any(tab.name == "two words" for tab in test.tabs()))
    code, said = call("runCommand", "echo never")
    test.check("a script runs no command without the setting", code == 1 and "disabled in the settings" in said)
    code, said = call("dance")
    test.check("a script hears of a method that is not there", code == 2 and "no method dance" in said)
    test.kudari.terminate()
    test.kudari.wait(10)
    code, said = call("addSession")
    test.check("a script hears that Kudari does not run", code == 1 and "not running" in said)
    test.opens("[Security]\nAllowRemoteCommands=true\n")
    test.check("a script may run a command where the user allows it", call("runCommand", "out") == (0, ""))
    test.becomes("the command runs in the terminal", lambda: "second" in test.terminal())


def finder(test):
    """What the terminals get when the Finder starts Kudari."""
    test.opens(finder=True)
    test.run("place")
    place = test.home / "place"
    found = test.wait(lambda: place.exists() and place.read_text("utf-8").split()) or ["", ""]
    test.check(f"a terminal begins at home: {found[0]}", Path(found[0]).resolve() == test.home)
    test.check(f"its programs know characters outside of ASCII: {found[1:]}", found[-1].endswith(".UTF-8"))


def screenshots(test):
    """The pictures of the README, which it only takes."""
    colors = {"comment": 32, "string": 33, "word": 35, "type": 36}
    words = re.compile(r"(?P<comment>//.*)|(?P<string>\"[^\"]*\")|(?P<word>\b(?:fn|for|let|match|mut|pub)\b)|(?P<type>\b[A-Z]\w+)")
    code = (ROOT / "crates/core/src/autostart.rs").read_text("utf-8").partition("pub fn current_program")
    code = words.sub(lambda found: f"\033[{colors[found.lastgroup]}m{found[0]}\033[0m", "".join(code[1:]))
    shown = {
        "bat": "\n".join(code.splitlines()[:17]),
        "git": "\n".join(f"\033[33m{commit}\033[0m {text}" for commit, text in (
            ("9d7da49", "test(macos): use the whole program"), ("069db74", "feat(macos): let VoiceOver read the terminals"),
            ("22da2e7", "fix(core): hide settings without a use"))),
        "tree": "\033[1;34mcrates/macos\033[0m\n├── \033[1;34mpackage\033[0m\n└── \033[1;34msrc\033[0m",
    }
    for name, text in shown.items():
        (test.home / "bin" / f"{name}.txt").write_text(text + "\n", encoding="utf-8")
        program = test.home / "bin" / name
        program.write_text('#!/bin/sh\ncat "$0.txt"\n', encoding="utf-8")
        program.chmod(0o755)
    prompt = r"PS1='\[\e[1;34m\]~/kudari\[\e[0m\] \[\e[1;32m\]❯\[\e[0m\] '"
    (test.home / ".shrc").write_text(prompt + "\n", encoding="utf-8")
    test.start("[Window]\nWidth=100\nHeight=55\n[Appearance]\nColorScheme=dark\n")

    def types(command):
        ready = test.wait(lambda: test.terminal().endswith("❯"), 30)
        test.type(command)
        test.keys(RETURN)
        return ready and test.wait(lambda: len(test.terminal().splitlines()) > 2 and test.terminal().endswith("❯"))
    drawn = types("bat autostart.rs")
    for _ in range(2):
        test.click(test.find("Button", "New Session"))
    test.wait(lambda: len(test.tabs()) == 3)
    test.click(test.tabs()[0])
    test.wait(lambda: len(test.terminal().splitlines()) > 2)
    test.keys(CONTROL, SHIFT, KEYS["8"])
    test.wait(lambda: len(test.terminals()) == 2)
    drawn = types("git log") and drawn
    types("tree crates")
    # The size of the terminals shows for a moment.
    time.sleep(3)
    test.picture("terminal", test.every("Window")[0])
    test.click(test.find("Button", "Open Menu"))
    test.press("MenuItem", "Settings")
    settings_window = test.wait(lambda: next((window for window in test.every("Window") if window.name == "Window"), None))
    time.sleep(1)
    test.picture("settings", settings_window)
    test.check("the pictures are taken", bool(drawn and settings_window))


def first_start(test):
    """The welcome."""
    test.start()
    test.becomes("the first start opens the window with the welcome", lambda: test.find("Sheet"), 30)
    test.picture("welcome")
    test.press("Button", "OK")
    test.becomes("the welcome is gone", lambda: not test.find("Sheet"))
    test.becomes("the terminal has the keyboard", lambda: any(terminal.focused for terminal in test.terminals()))


def main():
    folder = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "crates/macos/target")
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else folder / "debug/kudari-macos").resolve()
    parts = {part.__name__: part for part in (letters, first_start, terminals, search, dragging, window, menus, settings,
                                              scripts, finder, screenshots)}
    chosen = sys.argv[2:] or list(parts)
    if not binary.is_file() or any(part not in parts for part in chosen):
        print(f"No Kudari at {binary}, or no such part. There are: {', '.join(parts)}", file=sys.stderr)
        return 2
    checks, failed = 0, 0
    with tempfile.TemporaryDirectory() as tools:
        hands = Path(tools) / "hands"
        subprocess.run(["clang", "-fobjc-arc", "-Wall", "-Werror", "-framework", "Cocoa", "-o", hands, HERE / "hands.m"],
                       check=True)
        allowed = json.loads(subprocess.run([hands, "allowed"], capture_output=True, check=True).stdout)
        print("macOS allows:", ", ".join(name for name, given in allowed.items() if given) or "nothing", flush=True)
        # One after the other: there is one screen and one keyboard.
        for name in chosen:
            test = Test(binary, hands, name)
            print(f"== {name}", flush=True)
            try:
                parts[name](test)
                log = (test.work / "kudari.log").read_text(encoding="utf-8", errors="replace")
                test.check(f"nothing panicked ({name})", "panicked" not in log and test.kudari.poll() is None)
                test.picture("end")
            except (OSError, RuntimeError, AttributeError, IndexError, ValueError, subprocess.SubprocessError):
                traceback.print_exc(file=sys.stdout)
                test.check(f"the part {name} ends", False)
            finally:
                test.stop()
            checks, failed = checks + test.checks, failed + test.failed
    print(f"{checks} checks, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
