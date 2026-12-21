#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""End-to-end test of the interface for COSMIC.

    cargo build --manifest-path crates/cosmic/Cargo.toml
    tests/gui/cosmic.py [path/to/kudari-cosmic [part...]]

It runs Kudari in a cosmic-comp without a screen, inside of a headless labwc, with a real mouse and
keyboard. Nothing touches the desktop or the configuration of the user. The test finds everything
as a screen reader does, so Kudari needs no hooks for it, and what a screen reader cannot find
fails here as well. Each part has a desktop and a session bus of its own, and they run side by side.

Needs cosmic-comp, cosmic-settings with the themes, labwc, foot, grim, wlr-randr, python-gobject,
at-spi2-core, dbus-run-session, wayland-scanner, a C compiler and `wlr-protocols`. With
KUDARI_GUI_KEEP set to an absolute directory, the pictures and logs stay there after the test.
"""

import contextlib
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROGRAMS = ("cosmic-comp", "cosmic-settings", "labwc", "foot", "grim", "wlr-randr", "dbus-run-session", "wayland-scanner",
            "cc")
MOST_MINUTES = 5
# How often the menu opens and closes.
MENUS = 8

# The keys of a keyboard of the United States, by their codes in linux/input-event-codes.h.
KEYS = {"\n": 28, " ": 57, "-": 12, ".": 52, "/": 53}
for row, first in (("1234567890", 2), ("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)):
    KEYS.update({key: first + place for place, key in enumerate(row)})
ESCAPE, TAB, CTRL, SHIFT, RETURN = 1, 15, 29, 42, 28

# Programs for the terminals, with names that are quick to type.
COMMANDS = {
    "out": 'echo first; echo second',
    "many": 'seq 200',
    "size": 'stty size > "$HOME/size"',
}


class Screen:
    """The place and the size of something in the window, in pixels."""

    def __init__(self, extents):
        self.x, self.y, self.width, self.height = extents.x, extents.y, extents.width, extents.height

    def middle(self):
        return self.x + self.width // 2, self.y + self.height // 2


class Found:
    """A control as a screen reader knows it."""

    def __init__(self, node, inside):
        self.node, self.inside = node, inside
        self.role, self.name = node.get_role_name(), node.get_name() or ""
        self.faces = node.get_interfaces()
        states = node.get_state_set()
        self.states = {state.value_nick for state in states.get_states()}

    def place(self):
        return Screen(Atspi.Component.get_extents(self.node, Atspi.CoordType.WINDOW))

    def press(self):
        return Atspi.Action.do_action(self.node, 0)

    def set(self, value):
        return Atspi.Value.set_current_value(self.node, value)

    def value(self):
        return Atspi.Value.get_current_value(self.node)

    def text(self):
        return Atspi.Text.get_text(self.node, 0, Atspi.Text.get_character_count(self.node))


class Test:
    """The desktop, Kudari in it, and what was checked."""

    def __init__(self, binary, work):
        self.binary, self.work, self.home = binary, work, work / "home"
        self.checks, self.failed, self.pictures = 0, 0, 0
        self.programs, self.kudari, self.said, self.put_in = [], None, [], []
        self.area = (1280, 720)
        self.settings = work / "config/kudari-cosmic/kudari.ini"
        self.shortcuts = work / "config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom"

    # What the checks are made of.

    def check(self, name, passed):
        self.checks += 1
        if passed:
            print(f"ok    {name}", flush=True)
            return True
        self.failed += 1
        self.picture(f"failed-{self.failed}")
        (self.work / f"failed-{self.failed}.log").write_text(self.listing(), encoding="utf-8")
        print(f"FAIL  {name}", flush=True)
        return False

    def wait(self, condition, seconds=10.0):
        """Waits until it holds and gives what it gave. Meanwhile, the events of the bus come in."""
        end = time.monotonic() + seconds
        while True:
            while GLib.MainContext.default().iteration(False):
                pass
            try:
                result = condition()
            except (GLib.Error, AttributeError):
                # The control went away while it was asked, or is not there yet.
                result = None
            if result or time.monotonic() > end:
                return result
            time.sleep(0.03)

    def becomes(self, name, condition, seconds=10.0):
        result = self.wait(condition, seconds)
        self.check(name, bool(result))
        return result

    # The desktop.

    def spawn(self, arguments, log, display=None, **more):
        variables = dict(os.environ, **({"WAYLAND_DISPLAY": display} if display else {}))
        with open(self.work / f"{log}.log", "ab") as file:
            program = subprocess.Popen(arguments, stdout=file, stderr=file, stdin=subprocess.DEVNULL, env=variables,
                                       cwd=self.home, **more)
        self.programs.append(program)
        return program

    def start_desktop(self):
        runtime = Path(os.environ["XDG_RUNTIME_DIR"])
        os.environ.update(WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman")
        # The window of cosmic-comp fills the screen, so that its places are those of the screen.
        rules = ('<labwc_config><windowRules><windowRule identifier="*" serverDecoration="no">'
                 '<action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>')
        (self.work / "config/labwc").mkdir(parents=True)
        (self.work / "config/labwc/rc.xml").write_text(rules, encoding="utf-8")
        self.spawn(["labwc"], "labwc")
        if not self.wait((runtime / "wayland-0").exists):
            raise RuntimeError("labwc does not start")
        sizes = subprocess.run(["wlr-randr"], env=dict(os.environ, WAYLAND_DISPLAY="wayland-0"), capture_output=True,
                               text=True, check=True).stdout
        size = next(word for line in sizes.splitlines() if " px" in line for word in line.split() if "x" in word)
        self.area = tuple(int(side) for side in size.split("x"))
        os.environ["KUDARI_INPUT_AREA"] = size
        self.spawn(["cosmic-comp"], "cosmic-comp", "wayland-0")
        if not self.wait((runtime / "wayland-1").exists, 20):
            raise RuntimeError("cosmic-comp does not start")
        subprocess.run(["dbus-update-activation-environment", "WAYLAND_DISPLAY=wayland-1"], check=True)
        subprocess.run([HERE / "build-input.sh", self.work / "input"], check=True)
        # Without a keyboard and a mouse, nobody gets the focus and the pointer: these stay.
        self.spawn([self.work / "input", "stay", "640", "650"], "input", "wayland-0")

    def input(self, *arguments):
        subprocess.run([self.work / "input", *map(str, arguments)], check=True, stdout=subprocess.DEVNULL,
                       env=dict(os.environ, WAYLAND_DISPLAY="wayland-0"))

    def keys(self, *codes):
        self.input("key", *codes)

    def type(self, text):
        """Types it. Keys go down together, so each comes only once at a time."""
        part = []
        for letter in text:
            if KEYS[letter] in part:
                self.keys(*part)
                part = []
            part.append(KEYS[letter])
        self.keys(*part)

    def image(self, x=0, y=0, width=None, height=None):
        """The pixels of a part of the screen, as three bytes each."""
        place = f"{x},{y} {width or self.area[0]}x{height or self.area[1]}"
        picture = subprocess.run(["grim", "-g", place, "-t", "ppm", "-"], check=True, capture_output=True,
                                 env=dict(os.environ, WAYLAND_DISPLAY="wayland-0")).stdout
        return picture.split(b"\n255\n", 1)[1]

    def picture(self, name):
        subprocess.run(["grim", self.work / f"{name}.png"], check=False, stderr=subprocess.DEVNULL,
                       env=dict(os.environ, WAYLAND_DISPLAY="wayland-0"))

    def shows(self):
        """Whether the window is on the screen: without it, the upper edge is as the lower one."""
        left = self.area[0] // 2
        return self.image(left, 4, 200, 40) != self.image(left, self.area[1] - 44, 200, 40)

    # Kudari.

    def start(self, *arguments):
        self.kudari = self.spawn([self.binary, *arguments], "kudari", "wayland-1")

    def opens(self):
        """Starts it as on any day but the first."""
        self.settings.parent.mkdir(parents=True)
        self.settings.write_text("[Dialogs]\nFirstRun=false\n[Behavior]\nOpenAfterStart=true\n", encoding="utf-8")
        self.start()
        if not self.wait(lambda: self.find("terminal", state="focused") and self.terminal() == "$", 30):
            raise RuntimeError("Kudari does not open")

    def again(self, *arguments):
        """Starts it once more, which opens or closes the window of the first one."""
        variables = dict(os.environ, WAYLAND_DISPLAY="wayland-1")
        return subprocess.run([self.binary, *arguments], env=variables, cwd=self.home, timeout=20, check=False,
                              capture_output=True).returncode

    def tree(self):
        desktop = Atspi.get_desktop(0)
        found = []

        def walk(node, inside):
            control = Found(node, inside)
            found.append(control)
            for number in range(node.get_child_count()):
                child = node.get_child_at_index(number)
                if child:
                    walk(child, inside + [control])

        for number in range(desktop.get_child_count()):
            program = desktop.get_child_at_index(number)
            if program and "kudari" in (program.get_name() or ""):
                # What it keeps would be old, as only events renew it.
                program.set_cache_mask(Atspi.Cache.NONE)
                walk(program, [])
        return found

    def find(self, role, name=None, within=None, state=None):
        """The first control with this role, whose name begins so."""
        for control in self.tree():
            if (control.role == role and (name is None or control.name.startswith(name))
                    and (within is None or any(outer.name == within for outer in control.inside))
                    and (state is None or state in control.states)):
                return control
        return None

    def every(self, role, within=None):
        return [control for control in self.tree() if control.role == role
                and (within is None or any(outer.name == within for outer in control.inside))]

    def press(self, role, name, within=None):
        """Presses it as a screen reader does."""
        control = self.wait(lambda: self.find(role, name, within))
        if not control:
            raise RuntimeError(f"there is no {role} {name}")
        control.press()

    def listing(self):
        """All controls, to see afterwards what was there."""
        try:
            return "".join(f"{'  ' * len(control.inside)}{control.role} {control.name!r} {sorted(control.states)}\n"
                           for control in self.tree())
        except GLib.Error as error:
            return f"{error}\n"

    def corner(self):
        """Where the window is: in the middle of the upper edge."""
        frame = self.find("frame", "Kudari").place()
        return (self.area[0] - frame.width) // 2, 0

    def click(self, role, name, how="click"):
        """Clicks on it with the mouse."""
        def placed():
            control = self.find(role, name)
            return control.place() if control and control.place().width else None
        place = self.wait(placed)
        if not place:
            raise RuntimeError(f"there is no {role} {name} with a place")
        left, top = self.corner()
        x, y = place.middle()
        # After a menu, cosmic-comp tells of the first move as if the pointer were still there. A
        # hand moves more than once.
        self.input("move", left + x - 2, top + y)
        self.input(how, left + x, top + y)

    def terminal(self):
        """The text of the terminal with the keyboard."""
        terminal = self.find("terminal", state="focused")
        return terminal.text().rstrip() if terminal else ""

    def run(self, command):
        """Types a command, once the shell is there for it, and runs it, once it shows."""
        self.wait(lambda: self.terminal().endswith("$"))
        self.type(command)
        self.wait(lambda: self.terminal().endswith(f"$ {command}"))
        # What comes in the same moment as the end of the command counts as typed.
        time.sleep(0.3)
        self.keys(RETURN)

    def click_tab(self, number):
        """Clicks on a tab. The toolkit tells only where all of them are; they have the same width."""
        tabs = self.wait(lambda: self.find("page tab list", within="Kudari")).place()
        left, top = self.corner()
        width = tabs.width // len(self.every("page tab", "Kudari"))
        self.input("click", left + tabs.x + width * number + width // 3, top + tabs.middle()[1])

    def setting(self, name):
        if not self.settings.exists():
            return None
        lines = self.settings.read_text(encoding="utf-8").splitlines()
        return next((line.partition("=")[2] for line in lines if line.partition("=")[0] == name), None)

    def stop(self):
        for program in reversed(self.programs):
            if program.poll() is None:
                program.terminate()
        for program in self.programs:
            try:
                program.wait(5)
            except subprocess.TimeoutExpired:
                program.kill()


def first_start(test):
    """The welcome, and the shortcut from anywhere that it sets."""
    test.start()
    test.becomes("the first start opens the window with the welcome", lambda: test.find("dialog", "Welcome"), 30)
    keys = "Show/Hide Kudari"
    test.press("button", keys)
    test.becomes("the welcome waits for the keys", lambda: "Press" in test.find("button", keys).name)
    test.input("chord", CTRL, SHIFT, KEYS["y"])
    test.becomes("the welcome shows the keys", lambda: "Ctrl+Shift+Y" in test.find("button", keys).name)
    test.press("button", "OK")
    test.becomes("the welcome writes the shortcut where COSMIC reads it",
                 lambda: test.shortcuts.exists() and "Spawn" in test.shortcuts.read_text(encoding="utf-8"))
    test.becomes("the welcome is gone", lambda: not test.find("dialog"))
    entries = test.work / "config/autostart"
    test.check("Kudari starts with the session", entries.is_dir() and any(entries.iterdir()))
    test.becomes("the terminal has the keyboard", lambda: test.find("terminal", state="focused"))
    toggle = ("chord", CTRL, SHIFT, KEYS["y"])
    test.becomes("the window is on the screen", test.shows)

    def hidden():
        test.input(*toggle)
        return test.wait(lambda: not test.shows(), 1)
    # cosmic-comp reads the file a moment after it changed.
    test.becomes("the shortcut hides the window", hidden)
    test.input(*toggle)
    test.becomes("the shortcut shows the window", test.shows)


def second_start(test):
    """The window goes and comes when Kudari is started again, and the keyboard with it."""
    test.opens()
    test.check("a second start ends well", test.again() == 0)
    test.becomes("a second start hides the window", lambda: not test.shows())
    other = test.spawn(["foot", "sh", "-c", "cat > other"], "foot", "wayland-1")
    test.wait(lambda: (test.home / "other").exists())
    test.again()
    test.becomes("a second start shows the window over another program", lambda: test.find("terminal", state="focused"))
    test.run("out")
    test.becomes("the window has the keyboard at once", lambda: "second" in test.terminal())
    test.again()
    test.wait(lambda: not test.find("terminal", state="focused"))

    def typed():
        test.type("a\n")
        return (test.home / "other").read_text(encoding="utf-8")
    test.becomes("the other program gets the keyboard back", typed)
    other.terminate()
    test.again()
    test.wait(test.shows)


def ways_to_start(test):
    """From the menu of programs, with the session, and through the interface with Qt."""
    # Settings of the interface with Qt, from before this one was installed.
    (test.work / "config/kudarirc").write_text("[Dialogs]\nFirstRun=false\n[Window]\nHeight=77\n", encoding="utf-8")
    test.start("open")
    test.becomes("the start from the menu opens the window with the welcome", lambda: test.find("dialog", "Welcome"), 30)
    test.check("the settings of the interface with Qt are taken over", test.setting("Height") == "77")
    test.press("button", "OK")
    test.becomes("the welcome is gone", lambda: not test.find("dialog") and test.shows())
    test.check("a start with the session ends well", test.again("session") == 0)
    test.check("and leaves the window open", not test.wait(lambda: not test.shows(), 1))
    test.again()
    test.becomes("another start closes it", lambda: not test.shows())
    test.again("session")
    test.check("the start with the session leaves it closed", not test.wait(test.shows, 1))
    # Ten seconds after the login, what the interface with Qt passes on comes from the user.
    time.sleep(10)
    test.again("passed-on")
    test.becomes("the command of the interface with Qt opens it", test.shows)


def terminals(test):
    """Output, tabs and split terminals."""
    test.opens()
    test.said.clear()
    test.put_in.clear()
    test.run("out")
    test.becomes("a command runs", lambda: "first\nsecond\n" in test.terminal())
    test.becomes("a screen reader hears the output once", lambda: test.said)
    test.check("and not what was typed", [text.strip() for text in test.said] == ["first\nsecond"])
    # Screen readers also say text that a terminal puts in, as they do for the keys typed.
    test.check("not a second time as new text", not any("second" in text for text in test.put_in))
    test.run("many")
    test.becomes("output scrolls", lambda: test.terminal().endswith("200\n$"))
    test.click("button", "New Session")
    test.becomes("a click opens a tab", lambda: len(test.every("page tab")) == 2)
    test.becomes("the new tab is in front", lambda: "selected" in test.every("page tab")[1].states)
    test.becomes("its terminal is empty", lambda: test.terminal() == "$")
    test.click_tab(0)
    test.becomes("a click brings the first tab back", lambda: test.terminal().endswith("200\n$"))
    test.keys(CTRL, SHIFT, KEYS["t"])
    test.becomes("the keys open a tab", lambda: len(test.every("page tab")) == 3)
    test.run("exit")
    test.becomes("a tab goes with its shell", lambda: len(test.every("page tab")) == 2)
    test.run("size")
    before = test.wait(lambda: (test.home / "size").read_text(encoding="utf-8").split())
    (test.home / "size").unlink()
    test.keys(CTRL, SHIFT, KEYS["9"])
    test.becomes("the keys split the terminal", lambda: len(test.every("terminal")) == 2)
    test.run("size")
    after = test.wait(lambda: (test.home / "size").exists() and (test.home / "size").read_text(encoding="utf-8").split())
    # Each one has a scrollbar.
    test.check("the new terminal has half of the width",
               before and after and after[0] == before[0] and 0.45 < int(after[1]) / int(before[1]) <= 0.5)
    test.run("exit")
    test.becomes("the other one has all of it again", lambda: len(test.every("terminal")) == 1)


def menus(test):
    """The menu of the window, what it opens, and the keyboard after it."""
    test.opens()
    test.click("button", "Open Menu")
    test.becomes("a click opens the menu", lambda: test.find("menu item", "About Kudari"))
    named = [control for control in test.tree() if control.role.endswith("menu item")]
    test.check("every entry has a name", named and all(control.name for control in named))
    test.keys(ESCAPE)
    test.becomes("Escape closes the menu", lambda: not test.find("menu"))
    test.becomes("the terminal has the keyboard again", lambda: test.find("terminal", state="focused"))
    test.click("button", "Open Menu")
    test.press("menu item", "About Kudari")
    test.becomes("the menu opens the dialog about Kudari", lambda: test.find("dialog", "Kudari", state="focused"))
    test.keys(ESCAPE)
    test.becomes("Escape closes the dialog", lambda: not test.find("dialog"))
    # Whether the keyboard comes back may depend on the moment.
    back = 0
    for _ in range(MENUS):
        test.click("button", "Open Menu")
        test.press("menu item", "About Kudari")
        back += bool(test.wait(lambda: test.find("dialog", "Kudari", state="focused"), 3))
        test.press("button", "Close")
        test.wait(lambda: not test.find("dialog"))
    test.check("the window has the keyboard after each menu", back == MENUS)
    test.run("out")
    test.becomes("the keys go to the terminal again", lambda: test.terminal().endswith("first\nsecond\n$"))
    test.click("terminal", "", "rclick")
    test.becomes("the right button opens the menu of the terminal", lambda: test.find("menu"))
    test.keys(ESCAPE)
    test.becomes("Escape closes it", lambda: not test.find("menu"))


def search(test):
    """The search bar and what it finds."""
    test.opens()
    test.run("many")
    test.wait(lambda: test.terminal().endswith("200\n$"))
    test.keys(CTRL, SHIFT, KEYS["f"])
    test.becomes("the keys open the search", lambda: test.find("entry", "Find in the terminal", state="focused"))
    test.type("42")
    test.becomes("the search goes to what it finds", lambda: "142" in test.find("terminal").text().split())
    test.keys(ESCAPE)
    test.becomes("Escape closes the search", lambda: not test.find("entry"))
    test.becomes("the terminal has the keyboard after the search", lambda: test.find("terminal", state="focused"))


def settings(test):
    """The window with the settings: its pages, its search, and that they work at once."""
    test.opens()
    test.keys(CTRL, 51)
    test.becomes("the keys open the settings", lambda: test.find("frame", "Settings"))
    pages = [page.name for page in test.wait(lambda: test.every("page tab", "Settings"))]
    unnamed = []
    for page in pages:
        test.press("page tab", page, "Settings")
        test.becomes(f"the page {page} opens", lambda page=page: "selected" in
                     test.find("page tab", page, "Settings").states)
        unnamed += [f"{page}: {control.role}" for control in test.tree() if not control.name
                    and control.role in ("button", "check box", "combo box", "entry", "slider", "spin button")]
    test.check(f"every control has a name {' '.join(unnamed)}".rstrip(), not unnamed)
    test.press("page tab", "Window", "Settings")
    height = test.wait(lambda: test.find("spin button", "Height"))
    before = test.find("frame", "Kudari").place().height
    height.set(70)
    test.becomes("a setting reaches the file", lambda: test.setting("Height") == "70")
    test.becomes("the window follows it at once", lambda: test.find("frame", "Kudari").place().height > before * 1.3)
    test.find("spin button", "Height").set(50)
    test.wait(lambda: test.setting("Height") == "50")
    field = test.find("entry", "Find a setting", "Settings")
    Atspi.EditableText.set_text_contents(field.node, "hieght")
    test.becomes("the search forgives a typing error", lambda: test.find("button", "Height", "Settings"))
    test.keys(ESCAPE)
    test.becomes("Escape leaves the search first", lambda: test.find("spin button", "Height", "Settings"))
    test.keys(ESCAPE)
    test.becomes("Escape closes the settings", lambda: not test.find("frame", "Settings"))
    test.becomes("the terminal has the keyboard after the settings", lambda: test.find("terminal", state="focused"))


def look(test):
    """The colors of COSMIC, as they change while Kudari runs."""
    test.opens()
    folder = test.work / "config/cosmic/com.system76.CosmicTheme.Mode/v1"
    folder.mkdir(parents=True, exist_ok=True)

    def bright():
        pixels = test.image(test.area[0] // 2, 60, 200, 40)
        return sum(pixels) / len(pixels)

    def becomes(dark):
        (folder / "new").write_text(str(dark).lower(), encoding="utf-8")
        (folder / "new").rename(folder / "is_dark")
        return test.wait(lambda: (bright() < 110) == dark and (bright() > 145) != dark)
    test.check("the terminal is light with a light theme", becomes(False))
    test.check("the terminal is dark with a dark theme", becomes(True))


def end(test):
    """Quitting asks when several sessions would end."""
    test.opens()
    test.click("button", "New Session")
    test.wait(lambda: len(test.every("page tab")) == 2)
    test.click("button", "Quit")
    test.becomes("quitting asks with several sessions", lambda: test.find("dialog", state="focused"))
    test.keys(ESCAPE)
    test.becomes("Escape keeps Kudari running", lambda: not test.find("dialog") and test.kudari.poll() is None)
    test.click("button", "Quit")
    test.wait(lambda: test.find("dialog"))
    test.press("button", "Quit", test.find("dialog").name)
    test.becomes("Kudari ends well", lambda: test.kudari.poll() is not None and test.kudari.returncode == 0)
    test.start()
    test.becomes("the next start opens without the welcome",
                 lambda: test.find("terminal", state="focused") and not test.find("dialog"), 30)
    # A crash at the end comes and goes with the order in which the threads stop.
    ends = []
    for _ in range(5):
        test.click("button", "Quit")
        test.wait(lambda: test.kudari.poll() is not None)
        ends.append(test.kudari.poll())
        test.start()
        test.wait(lambda: test.find("terminal", state="focused"), 30)
    test.check(f"it ends well every time {ends if any(ends) or None in ends else ''}".rstrip(), ends == [0] * 5)


PARTS = {part.__name__: part for part in (first_start, second_start, ways_to_start, terminals, menus, search, settings, look, end)}


def inside(binary, work, part):
    """A part of the test, on a bus of its own."""
    # What the bus starts prints to the output of this program as well.
    with open(work / "report", "w", encoding="utf-8") as report, contextlib.redirect_stdout(report):
        return check_part(Test(binary, work), part)


def check_part(test, part):
    """Starts the desktop and does the part."""

    def hears(event):
        if isinstance(event.any_data, str):
            (test.said if event.type.startswith("object:announcement") else test.put_in).append(event.any_data)
    try:
        test.start_desktop()
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus",
                        "--method", "org.freedesktop.DBus.Properties.Set", "org.a11y.Status", "IsEnabled", "<true>"],
                       check=True, stdout=subprocess.DEVNULL)
        Atspi.init()
        listener = Atspi.EventListener.new(hears)
        listener.register("object:announcement")
        listener.register("object:text-changed:insert")
        PARTS[part](test)
        log = (test.work / "kudari.log").read_text(encoding="utf-8", errors="replace")
        test.check(f"nothing panicked ({part})", "panicked" not in log)
        test.picture("end")
    except (GLib.Error, OSError, RuntimeError, AttributeError, IndexError, subprocess.SubprocessError):
        traceback.print_exc(file=sys.stdout)
        test.check(f"the part {part} ends", False)
    finally:
        test.stop()
    return 1 if test.failed else 0


def run(binary, part):
    """Runs a part with directories of its own, and gives what it printed."""
    work = Path(tempfile.mkdtemp())
    for name in ("home/bin", "config", "data", "cache", "state"):
        (work / name).mkdir(parents=True)
    (work / "run").mkdir(mode=0o700)
    for name, command in COMMANDS.items():
        program = work / "home/bin" / name
        program.write_text(f"#!/bin/sh\n{command}\n", encoding="utf-8")
        program.chmod(0o755)
    (work / "home/.shrc").write_text("PS1='$ '\n", encoding="utf-8")
    variables = {name: value for name, value in os.environ.items()
                 if name not in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "NO_AT_BRIDGE")}
    variables.update(KUDARI_GUI_TEST=str(work), HOME=str(work / "home"), XDG_RUNTIME_DIR=str(work / "run"),
                     XDG_CONFIG_HOME=str(work / "config"), XDG_DATA_HOME=str(work / "data"),
                     XDG_CACHE_HOME=str(work / "cache"), XDG_STATE_HOME=str(work / "state"),
                     XDG_CURRENT_DESKTOP="COSMIC", COSMIC_BACKEND="winit", LIBGL_ALWAYS_SOFTWARE="1",
                     LC_ALL="C.UTF-8", SHELL="/bin/sh", ENV=str(work / "home/.shrc"),
                     PATH=f"{work}/home/bin:{os.environ['PATH']}")
    # Services of the bus keep its output open after the test, so it goes to a file.
    command = ["dbus-run-session", "--", sys.executable, __file__, binary, part]
    with (open(work / "bus.log", "wb") as bus,
          subprocess.Popen(command, env=variables, stdout=bus, stderr=bus, start_new_session=True) as test):
        try:
            test.wait(MOST_MINUTES * 60)
        except subprocess.TimeoutExpired:
            pass
        # What the bus started belongs to the same session.
        try:
            os.killpg(test.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        ended = test.returncode
    report = work / "report"
    text = report.read_text(encoding="utf-8", errors="replace") if report.exists() else ""
    if ended is None:
        text += f"FAIL  the part {part} ends in time\n"
    elif ended and "FAIL" not in text:
        text += f"FAIL  the part {part} starts: the log of its bus says why\n"
    if keep := os.environ.get("KUDARI_GUI_KEEP"):
        (Path(keep) / part).mkdir(parents=True, exist_ok=True)
        for file in [*work.glob("*.png"), *work.glob("*.log")]:
            shutil.copy(file, Path(keep) / part)
    shutil.rmtree(work, ignore_errors=True)
    return text


def main():
    folder = os.environ.get("CARGO_TARGET_DIR") or HERE.parent.parent / "crates/cosmic/target"
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else Path(folder) / "debug/kudari-cosmic").resolve()
    parts = sys.argv[2:] or list(PARTS)
    if work := os.environ.get("KUDARI_GUI_TEST"):
        return inside(binary, Path(work), parts[0])
    if not binary.is_file():
        print(f"No Kudari at {binary}; build it with: cargo build --manifest-path crates/cosmic/Cargo.toml",
              file=sys.stderr)
        return 2
    missing = [program for program in PROGRAMS if not shutil.which(program)] + [
        part for part in parts if part not in PARTS]
    if missing:
        print(f"There is no {', '.join(missing)}", file=sys.stderr)
        return 2
    checks, failed = 0, 0
    # Each desktop draws with the processor.
    with ThreadPoolExecutor(max(1, len(os.sched_getaffinity(0)) // 2)) as several:
        for text in several.map(lambda part: run(binary, part), parts):
            print(text, end="", flush=True)
            lines = text.splitlines()
            failed += sum(line.startswith("FAIL") for line in lines)
            checks += sum(line.startswith(("ok ", "FAIL")) for line in lines)
    print(f"{checks} checks, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    if os.environ.get("KUDARI_GUI_TEST"):
        import gi
        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi, GLib
    sys.exit(main())
