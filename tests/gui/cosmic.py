#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""End-to-end test of the interface for COSMIC.

    cargo build --manifest-path crates/cosmic/Cargo.toml
    tests/gui/cosmic.py [path/to/kudari-cosmic [part]...]

It runs Kudari in a cosmic-comp without a screen, inside of a headless labwc, with a real mouse and
keyboard. Nothing touches the desktop or the configuration of the user. The test finds everything
as a screen reader does; `shared.py` has that, and the parts that every desktop has.

Needs cosmic-comp, cosmic-settings with the themes, labwc, foot, grim, wlr-randr, GTK 4, python-gobject,
at-spi2-core, dbus-run-session, wayland-scanner, a C compiler and `wlr-protocols`. With
KUDARI_GUI_KEEP set to an absolute directory, the pictures and logs stay there after the test.
"""

import os
import subprocess
import sys
import time
from pathlib import Path

import shared
from shared import CTRL, ESCAPE, HERE, KEYS, SHIFT


class Cosmic(shared.Test):
    """The desktop COSMIC."""

    FOLDER, PAGE, HIT, ABOUT = "kudari-cosmic", "page tab", "button", "Kudari"
    PROGRAMS = ("cosmic-comp", "cosmic-settings", "labwc", "foot", "grim", "wlr-randr", "wayland-scanner", "cc")
    VARIABLES = (("XDG_CURRENT_DESKTOP", "COSMIC"), ("COSMIC_BACKEND", "winit"))
    DISPLAY, BELOW = "wayland-1", (640, 690)

    def __init__(self, binary, work):
        super().__init__(binary, work)
        self.area, self.method = (1280, 720), None
        self.shortcuts = work / "config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom"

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
        subprocess.run([HERE / "build-input.sh", self.work / "input", self.work / "compose"], check=True)
        if self.part == "composing":
            self.method = self.spawn([self.work / "compose", "nihao", "你好"], "compose", self.DISPLAY,
                                     stdin=subprocess.PIPE, bufsize=0)
        # Without a keyboard and a mouse, nobody gets the focus and the pointer: these stay.
        self.spawn([self.work / "input", "stay", "640", "650"], "input", "wayland-0")

    def input(self, *arguments):
        subprocess.run([self.work / "input", *map(str, arguments)], check=True, stdout=subprocess.DEVNULL,
                       env=dict(os.environ, WAYLAND_DISPLAY="wayland-0"))

    def keys(self, *codes):
        self.input("key", *codes)

    def compose(self):
        self.method.stdin.write(b"\n")

    def composed(self):
        self.method.stdin.write(b"\n")

    def reach(self, x, y):
        """Moves there. After a menu, cosmic-comp tells of the first move as if the pointer were still
        where it was. A hand moves more than once."""
        self.input("move", x - 2, y)

    def click_at(self, x, y, right=False):
        self.reach(x, y)
        self.input("rclick" if right else "click", x, y)

    def drag(self, x, y, to_x, to_y):
        self.reach(x, y)
        self.input("drag", x, y, to_x, to_y)

    def open_page(self, name):
        self.press(self.PAGE, name, "Settings")

    def write(self, field, text):
        shared.Atspi.EditableText.set_text_contents(field.node, text)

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
        # One picture for both, as the window may come or go between two.
        pixels = self.image(self.area[0] // 2, 4, 200, self.area[1] - 8)
        part = 200 * 40 * 3
        return pixels[:part] != pixels[-part:]

    def bright(self):
        pixels = self.image(self.area[0] // 2, 60, 200, 40)
        return sum(pixels) / len(pixels)

    def darken(self, dark):
        folder = self.work / "config/cosmic/com.system76.CosmicTheme.Mode/v1"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "new").write_text(str(dark).lower(), encoding="utf-8")
        (folder / "new").rename(folder / "is_dark")

    def corner(self):
        """Where the window is: in the middle of the upper edge."""
        frame = self.find("frame", "Kudari").place()
        return (self.area[0] - frame.width) // 2, 0

    def tab(self, number):
        # The toolkit tells only where all of them are; they have the same width.
        tabs = self.wait(lambda: self.find("page tab list", within="Kudari")).place()
        left, top = self.corner()
        width = tabs.width // len(self.every("page tab", "Kudari"))
        return left + tabs.x + width * number + width // 3, top + tabs.middle()[1]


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


def settings_close(test):
    """The keyboard comes back from the settings. COSMIC may miss a request that comes after their
    window is gone, though only now and then, so the test reads what Kudari tells it."""
    os.environ["WAYLAND_DEBUG"] = "client"
    test.opens()
    log = test.work / "kudari.log"

    def told():
        return log.read_text(encoding="utf-8", errors="replace").splitlines()

    def closes():
        """Opens and closes them, and gives whether the request came first."""
        test.keys(CTRL, 51)
        test.wait(test.pages)
        # A screen reader finds them before they have the keyboard, and Escape would go to the terminal.
        test.wait(lambda: not test.find("terminal", state="focused"))
        before = len(told())
        test.keys(ESCAPE)
        if not test.wait(lambda: test.find("terminal", state="focused") and not test.find("frame", "Settings")):
            return False
        lines = told()[before:]
        asks = next(number for number, line in enumerate(lines) if ".set_keyboard_interactivity(1)" in line)
        sends = next(number for number, line in enumerate(lines) if number > asks and ".commit()" in line)
        goes = next(number for number, line in enumerate(lines) if "-> xdg_toplevel" in line and ".destroy()" in line)
        return sends < goes
    # Without the wait for COSMIC, the order is right by chance now and then.
    test.check("Kudari asks for the keyboard before the settings close", all([closes() for _ in range(10)]))


if __name__ == "__main__":
    sys.exit(shared.main(__file__, Cosmic, (first_start, ways_to_start, settings_close)))
