# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""What the tests of the interfaces for COSMIC and GNOME share.

A test has a class for its desktop, made from `Test`, and hands it to `main` with the parts that only
this desktop has. The parts here are for each of them: what the user does is the same everywhere.
The class says how the desktop starts and takes input, and what its toolkit calls some controls.

A test finds everything as a screen reader does, so Kudari needs no hooks for it, and what a screen
reader cannot find fails as well. Each part has a desktop and a session bus of its own, and they run
side by side. With KUDARI_GUI_KEEP set to an absolute directory, the pictures and logs stay there.
"""

import contextlib
import json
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

if os.environ.get("KUDARI_GUI_TEST"):
    import gi
    gi.require_version("Atspi", "2.0")
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import Atspi, GdkPixbuf, Gio, GLib  # noqa: F401

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
MOST_MINUTES = 5
# How long a hidden window takes at most to free its frames, in seconds, with the shortest setting.
HIDDEN = 7
# How often the menu opens and closes.
MENUS = 8

# The keys of a keyboard of the United States, by their codes in linux/input-event-codes.h.
KEYS = {"\n": 28, " ": 57, "-": 12, ".": 52, "/": 53}
for row, first in (("1234567890", 2), ("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)):
    KEYS.update({key: first + place for place, key in enumerate(row)})
ESCAPE, BACKSPACE, TAB, CTRL, SHIFT, RETURN, LEFT, F5 = 1, 14, 15, 29, 42, 28, 105, 63
# The name on the bus and the names of the interfaces, which all desktops have.
KUDARI = "io.github.marcjose.kudari"

# What needs a name to be of use.
NAMED = ("button", "check box", "combo box", "entry", "slider", "spin button", "switch", "toggle button")

# The roles of a dialog that tells something, and of one that asks.
DIALOGS = ("dialog", "alert")

# Programs for the terminals, with names that are quick to type.
COMMANDS = {
    "out": 'echo first; echo second',
    "many": 'seq 200',
    "size": 'stty size > "$HOME/size"',
    "keys": 'cat > "$HOME/keys"',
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

    # The directory of the settings, and what the toolkit calls some controls: the pages of the
    # settings, what their search finds, and the dialog about Kudari.
    FOLDER = PAGE = HIT = ABOUT = ""
    # Whether the toolkit tells which tab is in front.
    TELLS_FRONT = True
    # The programs that the desktop needs, and the variables for all of them.
    PROGRAMS, VARIABLES = (), ()
    # The log of the desktop, and what is a fault of Kudari in it.
    DESKTOP_LOG = ()
    # Where Kudari shows its windows.
    DISPLAY = ""
    # A place on the screen below the window.
    BELOW = (0, 0)

    def __init__(self, binary, work):
        self.binary, self.work, self.home = binary, work, work / "home"
        self.checks, self.failed = 0, 0
        self.programs, self.kudari, self.said, self.put_in = [], None, [], []
        # What is done now.
        self.part = ""
        self.settings = work / "config" / self.FOLDER / "kudari.ini"

    # What a desktop has to do.

    def start_desktop(self):
        """Starts it, and what it needs for input."""
        raise NotImplementedError

    def keys(self, *codes):
        """Presses these keys together."""
        raise NotImplementedError

    def click_at(self, x, y, right=False):
        """Clicks on this place of the screen."""
        raise NotImplementedError

    def drag(self, x, y, to_x, to_y):
        """Moves something with the left button held."""
        raise NotImplementedError

    def compose(self):
        """Lets an input method show a draft, as for Chinese."""
        raise NotImplementedError

    def composed(self):
        """Lets it write 你好 for the draft."""
        raise NotImplementedError

    def corner(self):
        """Where the window with the terminals is on the screen."""
        raise NotImplementedError

    def shows(self):
        """Whether the window is on the screen."""
        raise NotImplementedError

    def picture(self, name):
        """Keeps a picture of the screen."""
        raise NotImplementedError

    def bright(self):
        """How bright the terminal is, from 0 to 255."""
        raise NotImplementedError

    def darken(self, dark):
        """Gives the desktop its dark theme, or the light one."""
        raise NotImplementedError

    def tab(self, number):
        """A place on a tab, on the screen."""
        raise NotImplementedError

    def pages(self):
        """The names of the pages of the settings."""
        return [page.name for page in self.every(self.PAGE, "Settings")]

    def open_page(self, name):
        """Opens a page of the settings."""
        raise NotImplementedError

    def write(self, field, text):
        """Writes into an empty field."""
        raise NotImplementedError

    def press_row(self, name):
        """Does what the row with this name on the open page of the settings does."""
        row = self.wait(lambda: [control for control in self.tree() if control.name.startswith(name)
                                 and "Action" in control.faces])
        if not row:
            raise RuntimeError(f"there is no row {name}")
        row[0].press()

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

    def spawn(self, arguments, log, display=None, **more):
        variables = dict(os.environ, **({"WAYLAND_DISPLAY": display} if display else {}))
        with open(self.work / f"{log}.log", "ab") as file:
            program = subprocess.Popen(arguments, stdout=file, stderr=file, env=variables, cwd=self.home,
                                       **{"stdin": subprocess.DEVNULL, **more})
        self.programs.append(program)
        return program

    # Kudari.

    def start(self, *arguments):
        self.kudari = self.spawn([self.binary, *arguments], "kudari", self.DISPLAY)

    def opens(self, more=""):
        """Starts it as on any day but the first, with `more` in its settings."""
        self.settings.parent.mkdir(parents=True, exist_ok=True)
        lines = "[Dialogs]\nFirstRun=false\n[Behavior]\nOpenAfterStart=true\n"
        self.settings.write_text(lines + more, encoding="utf-8")
        self.start()
        if not self.wait(lambda: self.find("terminal", state="focused") and self.terminal() == "$", 30):
            raise RuntimeError("Kudari does not open")

    def again(self, *arguments):
        """Starts it once more, which opens or closes the window of the first one."""
        variables = dict(os.environ, WAYLAND_DISPLAY=self.DISPLAY)
        return subprocess.run([self.binary, *arguments], env=variables, cwd=self.home, timeout=20, check=False,
                              capture_output=True).returncode

    def type(self, text):
        """Types it. Keys go down together, so each comes only once at a time."""
        part = []
        for letter in text:
            if KEYS[letter] in part:
                self.keys(*part)
                part = []
            part.append(KEYS[letter])
        self.keys(*part)

    # What it shows.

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

    def dialog(self):
        """The dialog that has the keyboard, itself or with something in it."""
        for control in self.tree():
            if "focused" in control.states:
                for outer in (control, *control.inside):
                    if outer.role in DIALOGS:
                        return outer
        return None

    def asks(self):
        """Whether a dialog is there."""
        return any(control.role in DIALOGS for control in self.tree())

    def click(self, role, name, right=False):
        """Clicks on it with the mouse."""
        def placed():
            control = self.find(role, name)
            return control.place() if control and control.place().width else None
        place = self.wait(placed)
        if not place:
            raise RuntimeError(f"there is no {role} {name} with a place")
        left, top = self.corner()
        x, y = place.middle()
        self.click_at(left + x, top + y, right)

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

    def complaints(self, log="", *signs):
        """The lines of a log with one of these signs."""
        if not log:
            return []
        lines = (self.work / f"{log}.log").read_text(encoding="utf-8", errors="replace").splitlines()
        return [line for line in lines if any(sign in line for sign in signs)]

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



def second_start(test):
    """The window goes and comes when Kudari is started again, and the keyboard with it."""
    test.opens("[Window]\nReleaseGraphicsAfter=1\n")
    # A screen reader knows the window before it is drawn.
    test.becomes("the window shows", test.shows)
    test.check("a second start ends well", test.again() == 0)
    test.becomes("a second start hides the window", lambda: not test.shows())
    test.check("one with the session ends well", test.again("session") == 0)
    test.check("and leaves the window alone", not test.wait(test.shows, 1))
    other = test.spawn(["foot", "sh", "-c", "cat > other"], "foot", test.DISPLAY)
    test.wait(lambda: (test.home / "other").exists())

    def typed():
        """Whether the other program gets what the user types, which its window alone does not tell."""
        before = (test.home / "other").read_text(encoding="utf-8")
        test.type("a\n")
        return test.wait(lambda: (test.home / "other").read_text(encoding="utf-8") != before, 1)
    test.becomes("the other program has the keyboard", typed)
    # Desktops keep the keyboard from a window that opens while the user types elsewhere.
    test.type("a")
    test.again()
    test.becomes("a second start shows the window over another program", lambda: test.find("terminal", state="focused"))
    test.run("out")
    test.becomes("the window has the keyboard at once", lambda: "second" in test.terminal())
    test.again()
    test.wait(lambda: not test.find("terminal", state="focused"))
    test.becomes("the other program gets the keyboard back", typed)
    other.terminate()
    # Until the look at a hidden window has it free its frames.
    time.sleep(HIDDEN)
    test.again()
    test.wait(test.shows)
    test.picture("back")
    test.run("out")
    test.becomes("a window that was hidden for long shows its terminal again",
                 lambda: test.find("terminal", state="focused") and test.terminal().count("second") == 2)


def terminals(test):
    """Output, tabs and split terminals."""
    test.opens()
    # A prompt that comes only once the screen reader listens is said too, a moment after it shows.
    test.wait(lambda: test.said, 1)
    test.said.clear()
    test.put_in.clear()
    test.run("out")
    test.becomes("a command runs", lambda: "first\nsecond\n" in test.terminal())
    test.becomes("a screen reader hears the output once", lambda: test.said)
    heard = [text.strip() for text in test.said]
    right = heard == ["first\nsecond"]
    test.check("and not what was typed" if right else f"and not what was typed: {heard}", right)
    # Screen readers also say text that a terminal puts in, as they do for the keys typed.
    test.check("not a second time as new text", not any("second" in text for text in test.put_in))
    # A toolkit that has nothing to say of the look may stumble over the question.
    terminal = test.find("terminal").node
    with contextlib.suppress(GLib.Error):
        Atspi.Text.get_default_attributes(terminal)
        Atspi.Text.get_attribute_run(terminal, 1, True)
    test.check("a screen reader may ask how the text looks", not test.wait(lambda: test.kudari.poll() is not None, 0.5))
    test.said.clear()
    test.type("xy")
    test.wait(lambda: test.terminal().endswith("$ xy"))
    # What changes in the same moment still counts as the echo of the letters.
    time.sleep(0.5)
    test.keys(BACKSPACE)
    test.becomes("a letter goes", lambda: test.terminal().endswith("$ x"))
    test.keys(BACKSPACE)
    test.wait(lambda: test.terminal().endswith("$"))

    def again():
        """What a screen reader hears of the output from before, a moment after the change."""
        return [text for text in test.said if "second" in text]
    test.check(f"a screen reader hears nothing of the screen for that {test.wait(again, 1) or ''}".rstrip(), not again())
    test.run("many")
    test.becomes("output scrolls", lambda: test.terminal().endswith("200\n$"))
    test.click("button", "New Session")
    test.becomes("a click opens a tab", lambda: len(test.every("page tab")) == 2)
    if test.TELLS_FRONT:
        test.becomes("the new tab is in front", lambda: "selected" in test.every("page tab")[1].states)
    test.becomes("its terminal is empty", lambda: test.terminal() == "$")
    test.click_at(*test.tab(0))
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
    about = test.becomes("the menu opens the dialog about Kudari", test.dialog)
    test.check("the dialog has its name", about and about.name.startswith(test.ABOUT))
    test.keys(ESCAPE)
    test.becomes("Escape closes the dialog", lambda: not test.asks())
    # Whether the keyboard comes back may depend on the moment.
    back = 0
    for _ in range(MENUS):
        test.click("button", "Open Menu")
        test.press("menu item", "About Kudari")
        back += bool(test.wait(test.dialog, 3))
        test.press("button", "Close", about.name)
        test.wait(lambda: not test.asks())
    test.check("the window has the keyboard after each menu", back == MENUS)
    test.run("out")
    test.becomes("the keys go to the terminal again", lambda: test.terminal().endswith("first\nsecond\n$"))
    test.click("terminal", "", right=True)
    test.becomes("the right button opens the menu of the terminal", lambda: test.find("menu"))
    test.keys(ESCAPE)
    test.becomes("Escape closes it", lambda: not test.find("menu"))


def closing(test):
    """The question before a tab closes in which a program runs."""
    test.opens()
    test.wait(lambda: test.terminal().endswith("$"))
    test.keys(CTRL, SHIFT, KEYS["t"])
    test.becomes("a second tab opens", lambda: len(test.every("page tab")) == 2)
    test.run("sleep 60")
    time.sleep(0.5)
    test.keys(CTRL, SHIFT, KEYS["w"])
    asked = test.becomes("closing a tab with a running program asks", test.dialog)
    test.keys(ESCAPE)
    test.becomes("Escape closes the question", lambda: not test.asks())
    test.check("and the tab stays", len(test.every("page tab")) == 2)
    test.keys(CTRL, SHIFT, KEYS["w"])
    test.wait(test.dialog)
    if asked:
        test.press("button", "Close", asked.name)
    test.becomes("the button closes the tab", lambda: len(test.every("page tab")) == 1)
    test.keys(CTRL, SHIFT, KEYS["t"])
    test.wait(lambda: len(test.every("page tab")) == 2)
    test.wait(lambda: test.terminal().endswith("$"))
    test.keys(CTRL, SHIFT, KEYS["w"])
    test.becomes("a tab at its prompt closes without a question", lambda: len(test.every("page tab")) == 1)


def dragging(test):
    """What the mouse carries: selected text, and files from another program."""
    files = [test.work / name for name in ("a file", "another")]
    for file in files:
        file.write_text(file.name, encoding="utf-8")
    test.opens("[Terminal]\nDropUrlsAsText=false\nDragNeedsCtrl=false\n")
    test.run("out")
    test.wait(lambda: test.terminal().endswith("second\n$"))
    place = test.find("terminal").place()
    left, top = (corner + inside for corner, inside in zip(test.corner(), (place.x, place.y)))
    # The line below the command, whatever the size of the font.
    first, there = top + 28, (left + place.width // 2, top + place.height // 2)
    test.drag(left + 2, first, left + 70, first)
    # A press right after that counts as a double click.
    time.sleep(1)
    test.drag(left + 14, first, *there)
    test.becomes("selected text goes where the mouse drops it", lambda: test.terminal().endswith("$ first"))
    test.keys(CTRL, KEYS["u"])
    test.keys(CTRL, SHIFT, KEYS["t"])
    test.wait(lambda: len(test.every("page tab")) == 2 and test.terminal() == "$")
    (x, y), (right, _) = test.tab(0), test.tab(1)
    test.drag(x, y, right + (right - x) * 2 // 5, y)
    test.click_at(*test.tab(0))
    test.becomes("a tab goes where the mouse drops it", lambda: test.terminal() == "$")
    test.run("exit")
    test.wait(lambda: len(test.every("page tab")) == 1)
    other = test.spawn([sys.executable, HERE / "files.py", *files], "files", test.DISPLAY)
    log = test.work / "files.log"
    test.wait(lambda: "shows" in log.read_text(encoding="utf-8"), 20)
    time.sleep(1)

    def dropped():
        # A window that has just come can miss a press, and then there is nothing to drop.
        before = log.read_text(encoding="utf-8").count("drags")
        for _ in range(3):
            test.drag(*test.BELOW, *there)
            if test.wait(lambda: log.read_text(encoding="utf-8").count("drags") > before, 2):
                break
        return test.wait(lambda: test.find("menu item", "Copy Here"))
    test.check("a menu asks what to do with files", bool(dropped()))
    test.keys(ESCAPE)
    test.becomes("Escape closes the menu for files", lambda: not test.find("menu item", "Copy Here"))
    dropped()
    test.click_at(left + 40, top + place.height - 20)
    test.becomes("a click beside it as well", lambda: not test.find("menu item", "Copy Here"))
    dropped()
    test.press("menu item", "Copy Here")
    test.becomes("it copies them to the directory of the shell",
                 lambda: all((test.home / file.name).exists() for file in files))
    test.wait(lambda: not test.find("menu item"))
    dropped()
    test.press("menu item", "Paste Location")
    test.becomes("it types their paths", lambda: test.terminal().endswith(f"$ '{files[0]}' {files[1]}")
                 or test.terminal().endswith(f"$ '{files[0]}' '{files[1]}'"))
    other.terminate()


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
    test.keys(CTRL, SHIFT, KEYS["t"])
    test.wait(lambda: len(test.every("page tab")) == 2 and test.terminal() == "$")
    test.run("many")
    test.keys(CTRL, SHIFT, KEYS["f"])
    test.wait(lambda: test.find("entry", "Find in the terminal", state="focused"))
    test.type("49")
    test.keys(SHIFT, LEFT)
    test.type("8")
    test.becomes("the search keeps the keys to write with",
                 lambda: test.find("entry", "Find in the terminal").text() == "48")
    test.keys(CTRL, SHIFT, KEYS["w"])
    test.becomes("the other shortcuts work in the search", lambda: len(test.every("page tab")) == 1)
    test.becomes("and it ends with its tab", lambda: not test.find("entry") and test.find("terminal", state="focused"))


def composing(test):
    """Chinese and Japanese, which an input method composes."""
    test.opens()
    left, top = test.corner()

    def drafts():
        # Behind the prompt and the cursor, which blinks.
        test.picture("draft")
        picture = GdkPixbuf.Pixbuf.new_from_file(str(test.work / "draft.png")).new_subpixbuf(left + 36, top + 3, 24, 18)
        rows, row = picture.get_pixels(), picture.get_rowstride()
        width = picture.get_width() * picture.get_n_channels()
        return len({rows[row * line + x:row * line + x + 3] for line in range(18) for x in range(0, width - 2,
                    picture.get_n_channels())}) > 1
    test.check("the terminal is empty", not drafts())
    test.compose()
    test.becomes("the draft shows in the terminal", drafts)
    test.check("the shell does not get it", test.terminal() == "$")
    test.composed()
    test.becomes("the shell gets the text", lambda: test.terminal() == "$ 你好")
    test.keys(CTRL, SHIFT, KEYS["f"])
    test.wait(lambda: test.find("entry", "Find in the terminal", state="focused"))
    test.compose()
    time.sleep(0.5)
    test.composed()
    test.becomes("the search gets it as well", lambda: test.find("entry", "Find in the terminal").text() == "你好")


def edge(test):
    """The lower edge of the window, which the user drags."""
    test.opens()
    before = test.find("frame", "Kudari").place()
    left, top = test.corner()
    x, y = left + before.width // 2, top + before.height - 2
    test.drag(x, y, x, y + 100)
    test.becomes("the edge goes along with the mouse",
                 lambda: abs(test.find("frame", "Kudari").place().height - before.height - 100) < 12)
    test.becomes("the settings get the height", lambda: 60 <= int(test.setting("Height") or 0) <= 65)
    test.run("out")
    test.becomes("the terminal goes on", lambda: test.terminal().endswith("second\n$"))


def settings(test):
    """The window with the settings: its pages, its search, and that they work at once."""
    test.opens()
    test.keys(CTRL, 51)
    test.becomes("the keys open the settings", lambda: test.find("frame", "Settings"))
    pages = test.wait(test.pages)
    test.check("a screen reader finds the pages", pages and all(pages) and len(pages) >= 7)
    unnamed = []
    for page in pages:
        test.open_page(page)
        test.becomes(f"the page {page} opens", lambda page=page: "selected" in
                     test.find(test.PAGE, page, "Settings").states)
        unnamed += [f"{page}: {control.role}" for control in test.tree() if not control.name
                    and control.role in NAMED]
    test.check(f"every control has a name {' '.join(unnamed)}".rstrip(), not unnamed)
    test.open_page("Window")
    height = test.wait(lambda: test.find("spin button", "Height"))
    before = test.find("frame", "Kudari").place().height
    height.set(70)
    test.becomes("a setting reaches the file", lambda: test.setting("Height") == "70")
    test.becomes("the window follows it at once", lambda: test.find("frame", "Kudari").place().height > before * 1.3)
    test.find("spin button", "Height").set(50)
    test.wait(lambda: test.setting("Height") == "50")
    test.write(test.find("entry", "Find a setting", "Settings"), "hieght")
    test.becomes("the search forgives a typing error", lambda: test.find(test.HIT, "Height", "Settings"))
    test.keys(ESCAPE)
    test.becomes("Escape leaves the search first", lambda: test.find("spin button", "Height", "Settings"))
    test.keys(ESCAPE)
    test.becomes("Escape closes the settings", lambda: not test.find("frame", "Settings"))
    test.becomes("the terminal has the keyboard after the settings", lambda: test.find("terminal", state="focused"))


def look(test):
    """The colors of the desktop, as they change while Kudari runs."""
    test.opens()

    def becomes(dark):
        test.darken(dark)
        return test.wait(lambda: (test.bright() < 110) == dark and (test.bright() > 145) != dark)
    test.check("the terminal is light with a light theme", becomes(False))
    test.check("the terminal is dark with a dark theme", becomes(True))


class Agent:
    """An AI agent, as its client starts it."""

    def __init__(self, test):
        self.said = b""
        with open(test.work / "agent.log", "ab") as log:
            self.program = subprocess.Popen([test.binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                            stderr=log)
        test.programs.append(self.program)
        os.set_blocking(self.program.stdout.fileno(), False)
        self.ask(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                   "clientInfo": {"name": "test", "version": "1"}})
        test.wait(lambda: self.answer(1))
        self.ask(2, "tools/call", {"name": "list_terminals", "arguments": {}})

    def ask(self, number, method, parameters):
        line = {"jsonrpc": "2.0", "id": number, "method": method, "params": parameters}
        self.program.stdin.write(json.dumps(line).encode() + b"\n")
        self.program.stdin.flush()

    def answer(self, number):
        self.said += self.program.stdout.read() or b""
        answers = [json.loads(line) for line in self.said.split(b"\n")[:-1]]
        return next((answer["result"] for answer in answers if answer.get("id") == number), None)

    def end(self):
        self.program.stdin.close()
        self.program.wait(10)


def agents(test):
    """The question about an AI agent. It comes on its own, so what the user types must not allow it."""
    # In a low window, the dialog of GNOME gives the keyboard to another button by itself.
    test.opens("[Security]\nAllowAgentReading=true\n[Window]\nHeight=40\n")
    for name, key, closes in (("a space", KEYS[" "], False), ("Return", RETURN, False), ("Escape", ESCAPE, False),
                              ("a space in a window that opened again", KEYS[" "], True)):
        agent = Agent(test)
        test.becomes("Kudari asks about an agent", test.dialog)
        early = agent.answer(2)
        test.check(f"and the agent waits {early or ''}".rstrip(), not early)
        if closes:
            # The question waits, and some toolkits then choose anew what has the keyboard.
            test.again()
            test.wait(lambda: not test.shows())
            test.again()
            test.becomes("the question is still there", lambda: test.shows() and test.dialog())
        test.keys(key)
        # Some toolkits take a space for the button with the keyboard, others for nothing.
        answer = test.wait(lambda agent=agent: agent.answer(2), 1.5)
        test.check(f"{name} does not allow it", not answer or answer.get("isError"))
        if not answer:
            test.keys(ESCAPE)
        answer = test.becomes("the agent hears that it may not", lambda agent=agent: agent.answer(2))
        test.check("and nothing else", answer and answer.get("isError"))
        agent.end()
        test.becomes("the question is gone", lambda: not test.asks() and test.find("terminal", state="focused"))
    agent = Agent(test)
    test.press("button", "Allow", test.wait(test.dialog).name)
    answer = test.becomes("the user can allow an agent", lambda: agent.answer(2))
    test.check("which then sees the terminals", answer and not answer.get("isError"))
    agent.end()


def call(name, path, method, *arguments, interface=KUDARI):
    """Calls a method on the bus, with arguments as text in the form of GLib, and gives what it returns."""
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    # One alone is a tuple only with a comma.
    given = GLib.Variant.parse(None, f"({', '.join(arguments)}{',' * (len(arguments) == 1)})") if arguments else None
    answer = bus.call_sync(name, path, interface, method, given, None, Gio.DBusCallFlags.NONE, 5000).unpack()
    return answer[0] if answer else None


def scripts(test):
    """What scripts do over the bus, by the names that Yakuake has, and a table of keys from a file."""
    tables = test.work / "data/kudari/keytabs"
    tables.mkdir(parents=True)
    (tables / "mine.keytab").write_text('key F5 : "KEYTAB"\n', encoding="utf-8")
    test.opens("[Terminal]\nKeyBindings=mine\n")

    def sessions(method, *arguments):
        return call(KUDARI, "/kudari/sessions", method, *arguments)
    first = sessions("activeSessionId")
    new = sessions("addSessionTwoHorizontal")
    test.becomes("a script opens a tab", lambda: len(test.every("page tab")) == 2)
    test.check("with two terminals", len(sessions("terminalIdsForSessionId", str(new)).split(",")) == 2)
    call(KUDARI, "/kudari/tabs", "setTabTitle", str(new), "'from a script'")
    test.becomes("a script names the tab", lambda: test.find("page tab", "from a script"))
    sessions("removeSession", str(new))
    test.becomes("a script closes the tab", lambda: len(test.every("page tab")) == 1)
    test.check("and the first one is back", sessions("activeSessionId") == first)
    try:
        sessions("runCommand", "'out'")
        refused = False
    except GLib.Error as error:
        refused = "disabled in the settings" in error.message
    test.check("a script runs no commands before the user allows it", refused)
    test.keys(CTRL, 51)
    test.wait(test.pages)
    test.open_page("Security")
    test.press_row("Allow other programs to run commands")
    test.wait(lambda: test.setting("AllowRemoteCommands") == "true")
    test.keys(ESCAPE)
    test.wait(lambda: test.find("terminal", state="focused"))
    sessions("runCommand", "'out'")
    test.becomes("then it does", lambda: test.terminal().endswith("second\n$"))
    call(KUDARI, "/kudari/window", "toggleWindowState")
    test.becomes("a script hides the window", lambda: not test.shows())
    call(KUDARI, "/kudari/window", "toggleWindowState")
    test.becomes("and shows it", lambda: test.shows() and test.find("terminal", state="focused"))
    test.run("keys")
    test.keys(F5)
    test.becomes("a key sends what the file says", lambda: "KEYTAB" in test.terminal())


def yakuake(test):
    """What Yakuake left, at the first start and later."""
    left = test.work / "config/yakuakerc"
    left.write_text("[Window]\nWidth=61\n[Shortcuts]\nnew-session=Ctrl+Shift+Y\n", encoding="utf-8")
    test.start()
    test.becomes("the first start asks", test.dialog, 30)
    switch = "Take over settings from Yakuake"
    test.becomes("the welcome offers the settings of Yakuake", lambda: switch in [control.name for control in test.tree()])
    # A screen reader knows the window before it is drawn.
    test.wait(test.shows)
    time.sleep(1)
    test.picture("welcome")
    ok, window = test.find("button", "OK").place(), test.find("frame", "Kudari").place()
    test.check(f"its buttons are whole, {ok.height} high", ok.height >= 24 and ok.y + ok.height <= window.y + window.height)
    test.press("button", "OK")
    test.becomes("they are there", lambda: test.setting("Width") == "61" and not test.asks())
    test.wait(lambda: test.find("terminal", state="focused"))
    test.keys(CTRL, SHIFT, KEYS["y"])
    test.becomes("the shortcuts work at once", lambda: len(test.every("page tab")) == 2)
    left.write_text("[Window]\nWidth=62\n", encoding="utf-8")
    test.keys(CTRL, 51)
    test.wait(test.pages)
    test.open_page("Behavior")

    def asks():
        test.press_row("Import from Yakuake")
        return test.wait(lambda: test.find("button", "Continue"), 2)
    test.becomes("the settings ask before an import", asks)
    test.picture("question")
    test.keys(ESCAPE)
    test.becomes("Escape leaves it", lambda: not test.find("button", "Continue") and test.pages())
    test.check("and the settings as they are", test.setting("Width") == "61")
    test.wait(asks)
    test.press("button", "Continue")
    test.becomes("an import replaces them", lambda: test.setting("Width") == "62")
    test.wait(lambda: test.pages() and not test.asks())
    test.open_page("Window")
    test.becomes("the page has the new width", lambda: round(test.find("spin button", "Width").value()) == 62)


def tray(test):
    """The icon in a tray, and its menu."""
    icons = []

    def register(_connection, _sender, _path, _interface, _method, arguments, invocation):
        icons.append(arguments.unpack()[0])
        invocation.return_value(None)
    watcher = "org.kde.StatusNotifierWatcher"
    interface = Gio.DBusNodeInfo.new_for_xml(
        f"<node><interface name='{watcher}'><method name='RegisterStatusNotifierItem'>"
        "<arg type='s' direction='in'/></method></interface></node>").interfaces[0]
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    bus.register_object("/StatusNotifierWatcher", interface, register)
    # The tray comes after Kudari, as it may at the login.
    test.opens()
    Gio.bus_own_name_on_connection(bus, watcher, Gio.BusNameOwnerFlags.NONE)
    test.becomes("the icon is there", lambda: icons)

    def item(method, *arguments):
        call(icons[0], "/StatusNotifierItem", method, *arguments, interface="org.kde.StatusNotifierItem")
    item("Activate", "0", "0")
    test.becomes("a click on it hides the window", lambda: not test.shows())
    item("Activate", "0", "0")
    test.becomes("a click on it shows the window", test.shows)
    test.wait(lambda: test.find("terminal", state="focused"))
    item("Activate", "0", "0")
    test.wait(lambda: not test.shows())
    menu = "com.canonical.dbusmenu"

    def about():
        """The number of the entry."""
        _, layout = bus.call_sync(icons[0], "/MenuBar", menu, "GetLayout", GLib.Variant("(iias)", (0, -1, [])), None,
                                  Gio.DBusCallFlags.NONE, 5000).unpack()
        waits = [layout]
        while waits:
            number, properties, inside = waits.pop()
            if properties.get("label", "").startswith("About Kudari"):
                return number
            waits.extend(inside)
        return None
    entry = test.becomes("its menu is that of the window", about)
    call(icons[0], "/MenuBar", "Event", str(entry), "'clicked'", "<''>", "uint32 0", interface=menu)
    test.becomes("a dialog from there opens the window", lambda: test.shows() and test.dialog())
    test.keys(ESCAPE)
    test.becomes("the terminal has the keyboard after it", lambda: test.find("terminal", state="focused"))
    test.keys(CTRL, 51)
    test.wait(test.pages)
    test.open_page("Behavior")
    test.press_row("Show an icon in the system tray")
    names = "/org/freedesktop/DBus"
    test.becomes("the settings take the icon away", lambda: not call(
        "org.freedesktop.DBus", names, "NameHasOwner", f"'{icons[0]}'", interface="org.freedesktop.DBus"))


def end(test):
    """Quitting asks when several sessions would end."""
    test.opens()
    test.click("button", "New Session")
    test.wait(lambda: len(test.every("page tab")) == 2)
    test.click("button", "Quit")
    test.becomes("quitting asks with several sessions", test.dialog)
    test.keys(ESCAPE)
    test.becomes("Escape keeps Kudari running", lambda: not test.asks() and test.kudari.poll() is None)
    test.click("button", "Quit")
    test.press("button", "Quit", test.wait(test.dialog).name)
    test.becomes("Kudari ends well", lambda: test.kudari.poll() is not None and test.kudari.returncode == 0)
    test.start()
    test.becomes("the next start opens without the welcome",
                 lambda: test.find("terminal", state="focused") and not test.asks(), 30)
    # A crash at the end comes and goes with the order in which the threads stop.
    ends = []
    for _ in range(5):
        test.click("button", "Quit")
        test.wait(lambda: test.kudari.poll() is not None)
        ends.append(test.kudari.poll())
        test.start()
        test.wait(lambda: test.find("terminal", state="focused"), 30)
    test.check(f"it ends well every time {ends if any(ends) or None in ends else ''}".rstrip(), ends == [0] * 5)


SHARED = (second_start, terminals, menus, closing, dragging, search, composing, edge, settings, look, agents,
          scripts, yakuake, tray, end)


def do_part(test, part):
    """Starts the desktop and does the part, which is on a bus of its own."""

    def hears(event):
        if isinstance(event.any_data, str):
            (test.said if event.type.startswith("object:announcement") else test.put_in).append(event.any_data)
    try:
        test.part = part.__name__
        test.start_desktop()
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus",
                        "--method", "org.freedesktop.DBus.Properties.Set", "org.a11y.Status", "IsEnabled", "<true>"],
                       check=True, stdout=subprocess.DEVNULL)
        Atspi.init()
        listener = Atspi.EventListener.new(hears)
        listener.register("object:announcement")
        listener.register("object:text-changed:insert")
        part(test)
        complaints = test.complaints("kudari", "panicked") + test.complaints(*test.DESKTOP_LOG)
        test.check(f"nothing panicked, and the desktop is content ({part.__name__}) {' '.join(complaints)}".rstrip(),
                   not complaints)
        test.picture("end")
    except (GLib.Error, OSError, RuntimeError, AttributeError, IndexError, subprocess.SubprocessError):
        traceback.print_exc(file=sys.stdout)
        test.check(f"the part {part.__name__} ends", False)
    finally:
        test.stop()
    return 1 if test.failed else 0


def run(script, desktop, binary, part):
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
                     LIBGL_ALWAYS_SOFTWARE="1", LC_ALL="C.UTF-8", SHELL="/bin/sh", ENV=str(work / "home/.shrc"),
                     PATH=f"{work}/home/bin:{os.environ['PATH']}", **dict(desktop.VARIABLES))
    # Services of the bus keep its output open after the test, so it goes to a file.
    command = ["dbus-run-session", "--", sys.executable, script, binary, part]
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


def main(script, desktop, parts):
    """Does the parts of a test, or those that the user names after the program."""
    crate = f"crates/{Path(script).stem}"
    folder = os.environ.get("CARGO_TARGET_DIR") or ROOT / crate / "target"
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else Path(folder) / "debug" / desktop.FOLDER).resolve()
    parts = {part.__name__: part for part in (*parts, *SHARED)}
    chosen = sys.argv[2:] or list(parts)
    if work := os.environ.get("KUDARI_GUI_TEST"):
        # What the bus starts prints to the output of this program as well.
        with open(Path(work) / "report", "w", encoding="utf-8") as report, contextlib.redirect_stdout(report):
            return do_part(desktop(binary, Path(work)), parts[chosen[0]])
    if not binary.is_file():
        print(f"No Kudari at {binary}; build it with: cargo build --manifest-path {crate}/Cargo.toml", file=sys.stderr)
        return 2
    missing = [program for program in ("dbus-run-session", *desktop.PROGRAMS) if not shutil.which(program)] + [
        part for part in chosen if part not in parts]
    if missing:
        print(f"There is no {', '.join(missing)}", file=sys.stderr)
        return 2
    checks, failed = 0, 0
    # Each desktop draws with the processor.
    with ThreadPoolExecutor(max(1, len(os.sched_getaffinity(0)) // 2)) as several:
        for text in several.map(lambda part: run(script, desktop, binary, part), chosen):
            print(text, end="", flush=True)
            lines = text.splitlines()
            failed += sum(line.startswith("FAIL") for line in lines)
            checks += sum(line.startswith(("ok ", "FAIL")) for line in lines)
    print(f"{checks} checks, {failed} failed")
    return 1 if failed else 0
