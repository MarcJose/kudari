#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""End-to-end test of the interface for GNOME and of its extension for GNOME Shell.

    cargo build --manifest-path crates/gnome/Cargo.toml
    tests/gui/gnome.py [path/to/kudari-gnome [part]...]

It runs Kudari in a GNOME Shell without a screen, with a mouse and a keyboard that the shell makes.
Nothing touches the desktop or the configuration of the user, nor the services of the system: each
part has a bus for them of its own, with nobody there. The test finds everything as a screen reader
does; `shared.py` has that, and the parts that every desktop has.

With the program of an installed package, it uses the extension of that package.

Needs gnome-shell, foot, GTK 4, python-gobject, at-spi2-core and dbus-run-session. With KUDARI_GUI_KEEP set
to an absolute directory, the pictures and logs stay there after the test.
"""

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import shared
from shared import CTRL, KEYS, RETURN, ROOT

EXTENSION = "kudari@marcjose.github.io"
PROGRAM = "io.github.marcjose.kudari.gnome"
F12 = 88
# The height of the bar at the top of the screen.
BAR = 32
# A bus as that of the system, where everyone may do everything.
SYSTEM = """<busconfig><type>system</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"""
# What the test needs in the shell. The seat makes a keyboard and a mouse as if they were plugged in.
SHELL = """
const {Clutter, GLib} = imports.gi;
const seat = global.stage.context.get_backend().get_default_seat();
globalThis.kudariTest = {
    keyboard: seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE),
    mouse: seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE),
    key(code, down) {
        this.keyboard.notify_key(GLib.get_monotonic_time(), code, Clutter.KeyState[down ? 'PRESSED' : 'RELEASED']);
    },
    move(x, y) {
        this.mouse.notify_absolute_motion(GLib.get_monotonic_time(), x, y);
    },
    button(button, down) {
        this.mouse.notify_button(GLib.get_monotonic_time(), button, Clutter.ButtonState[down ? 'PRESSED' : 'RELEASED']);
    },
    // Two fingers on a touchpad: by so many pixels, and then away from it.
    scroll(pixels) {
        this.mouse.notify_scroll_continuous(GLib.get_monotonic_time(), 0, pixels, Clutter.ScrollSource.FINGER,
            pixels ? Clutter.ScrollFinishFlags.NONE : Clutter.ScrollFinishFlags.VERTICAL);
    },
    // How far above its place the window is, in each frame.
    ways: [],
    watch() {
        this.ways = [];
        this.watched = global.stage.connect('after-paint', () => {
            const actor = this.actor('Kudari');
            if (actor?.visible)
                this.ways.push(Math.round(actor.translation_y));
        });
    },
    unwatch() {
        global.stage.disconnect(this.watched);
        return this.ways;
    },
    actor: title => global.get_window_actors().find(actor => actor.meta_window.get_title() === title),
    place(title) {
        const place = this.actor(title)?.meta_window.get_frame_rect();
        return place ? [place.x, place.y, place.width, place.height] : null;
    },
};
Main.overview.hide();
Main.messageTray.bannerBlocked = true;
"""


class Gnome(shared.Test):
    """The desktop GNOME."""

    FOLDER, PAGE, HIT, ABOUT = "kudari-gnome", "list item", "list item", "About"
    PROGRAMS = ("gnome-shell", "foot", "gsettings", "glib-compile-schemas", "dbus-daemon", "ibus-daemon")
    VARIABLES = (("XDG_CURRENT_DESKTOP", "GNOME"), ("XDG_SESSION_TYPE", "wayland"))
    DISPLAY, BELOW = "gnome-test", (640, 850)
    # What the extension does wrong shows only there.
    DESKTOP_LOG = ("shell", "JS ERROR", "libmutter-CRITICAL", "Clutter-CRITICAL", "GLib-GObject-CRITICAL")
    # The tabs of `libadwaita` do not.
    TELLS_FRONT = False

    def __init__(self, binary, work):
        super().__init__(binary, work)
        self.bus = None

    def start_desktop(self):
        system = self.work / "system"
        (self.work / "system.conf").write_text(SYSTEM.format(system), encoding="utf-8")
        self.spawn(["dbus-daemon", f"--config-file={self.work}/system.conf", "--nofork"], "system-bus")
        self.wait(system.exists)
        os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = f"unix:path={system}"
        # A package brings its own extension and desktop file.
        if not (Path(self.binary).parent.parent / "share/gnome-shell/extensions" / EXTENSION).exists():
            self.install()
        self.gsettings("org.gnome.shell", "welcome-dialog-last-shown-version", "99")
        self.gsettings("org.gnome.desktop.interface", "enable-hot-corners", "false")
        if self.part == "composing":
            subprocess.run([ROOT / "tests/gui/compose.py", self.work], check=True)
            os.environ["IBUS_COMPONENT_PATH"] = f"{self.work}:/usr/share/ibus/component"
            # On Fedora, IBus has a list of the methods for all users, and then looks for no other.
            daemon = self.home / "bin/ibus-daemon"
            daemon.write_text(f'#!/bin/sh\nexec {shutil.which("ibus-daemon")} --cache=none "$@"\n', encoding="utf-8")
            daemon.chmod(0o755)
            self.gsettings("org.gnome.desktop.input-sources", "sources", "[('ibus', 'kudari-test')]")
        screens = ["--virtual-monitor", "1280x900"] * (2 if self.part == "screens" else 1)
        # Only with this does the shell run what the test asks for.
        shell = self.spawn(["gnome-shell", "--headless", "--unsafe-mode", "--wayland-display", self.DISPLAY,
                            *screens], "shell")
        self.bus = shared.Gio.bus_get_sync(shared.Gio.BusType.SESSION)
        started = self.wait(lambda: shell.poll() is not None or self.shell("Main.layoutManager._startingUp") is False, 60)
        if not started or shell.poll() is not None:
            raise RuntimeError("GNOME Shell does not start")
        self.shell(f"(() => {{{SHELL}}})()")
        self.shell("kudariTest.move(640, 700)")

    def install(self):
        """Puts the extension and the desktop file where the desktop finds them for this user."""
        extension = self.work / "data/gnome-shell/extensions" / EXTENSION
        shutil.copytree(ROOT / "crates/gnome/extension", extension)
        subprocess.run(["glib-compile-schemas", "--strict", extension / "schemas"], check=True)
        # The extension starts Kudari with it, as the menu of the programs does.
        (self.work / "data/applications").mkdir()
        (self.work / f"data/applications/{PROGRAM}.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Kudari\nExec={self.binary} open\n", encoding="utf-8")

    def gsettings(self, schema, key, value):
        subprocess.run(["gsettings", "set", schema, key, value], check=True)

    def shell(self, script):
        """Runs it in the shell and gives what it gave."""
        call = shared.GLib.Variant("(s)", (script,))
        done, result = self.bus.call_sync("org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "Eval", call, None,
                                          shared.Gio.DBusCallFlags.NO_AUTO_START, 10000, None).unpack()
        if not done:
            raise RuntimeError(f"the shell says {result}")
        return json.loads(result) if result else None

    def keys(self, *codes):
        for code in codes:
            self.shell(f"kudariTest.key({code}, true)")
        # Held for a moment as by a hand: a menu gets the keyboard only for a key that is down.
        time.sleep(0.05)
        for code in reversed(codes):
            self.shell(f"kudariTest.key({code}, false)")

    def click_at(self, x, y, right=False):
        self.shell(f"kudariTest.move({x - 2}, {y})")
        self.shell(f"kudariTest.move({x}, {y})")
        self.shell(f"kudariTest.button({3 if right else 1}, true)")
        time.sleep(0.05)
        self.shell(f"kudariTest.button({3 if right else 1}, false)")

    def drag(self, x, y, to_x, to_y):
        self.shell(f"kudariTest.move({x}, {y})")
        self.shell("kudariTest.button(1, true)")
        for step in range(1, 11):
            time.sleep(0.03)
            self.shell(f"kudariTest.move({x + (to_x - x) * step // 10}, {y + (to_y - y) * step // 10})")
        time.sleep(0.2)
        self.shell("kudariTest.button(1, false)")

    def compose(self):
        # GNOME starts IBus with the session, but waits for neither that nor the method.
        self.wait(lambda: subprocess.run(["ibus", "engine"], capture_output=True, text=True,
                                         check=False).stdout.strip() == "kudari-test", 30)
        self.type("nihao")

    def composed(self):
        self.keys(57)

    def pages(self):
        # Rows of the pages are list items as well, but no choice among others.
        return [page.name for page in self.every(self.PAGE, "Settings") if "selectable" in page.states]

    def open_page(self, name):
        # The rows of GTK offer readers no action, so this is for the mouse.
        place = self.wait(lambda: self.find(self.PAGE, name, "Settings").place())
        left, top = self.place("Settings")[:2]
        x, y = place.middle()
        self.click_at(left + x, top + y)

    def press_row(self, name):
        # The rows offer readers no action here either, and the search brings one to where the mouse can.
        self.keys(CTRL, KEYS["f"])
        self.wait(lambda: self.find("entry", "Find a setting", "Settings", "focused"))
        self.type(name.lower())
        self.wait(lambda: self.find("list item", name, "Settings"))
        self.keys(RETURN)

        def rests():
            """Its place, once the page has scrolled there."""
            before = self.last
            rows = [control for role in ("list item", "switch") for control in self.every(role, "Settings")]
            place = next(row for row in rows if row.name.startswith(name)).place()
            self.last = (place.x, place.y)
            return self.last == before and not self.find("entry", "Find a setting", "Settings").text() and place
        self.last = None
        x, y = self.wait(rests).middle()
        left, top = self.place("Settings")[:2]
        self.click_at(left + x, top + y)

    def write(self, field, text):
        # GTK lets no reader write, so this one types.
        self.type(text)

    def place(self, title="Kudari"):
        """Where a window is on the screens, once it is there: x, y, width and height."""
        return self.wait(lambda: self.shell(f"kudariTest.place({title!r})"))

    def corner(self):
        return self.place()[:2]

    def shows(self):
        return bool(self.shell("Boolean(kudariTest.actor('Kudari')?.visible)"))

    def picture(self, name):
        try:
            self.bus.call_sync("org.gnome.Shell", "/org/gnome/Shell/Screenshot", "org.gnome.Shell.Screenshot",
                               "Screenshot", shared.GLib.Variant("(bbs)", (False, False, str(self.work / f"{name}.png"))),
                               None, shared.Gio.DBusCallFlags.NO_AUTO_START, 10000, None)
        except shared.GLib.Error as error:
            print(f"no picture: {error}")

    def bright(self):
        self.picture("bright")
        x, y, width, height = self.place()
        picture = shared.GdkPixbuf.Pixbuf.new_from_file(str(self.work / "bright.png"))
        part = picture.new_subpixbuf(x + width // 2, y + height // 2, 200, 40)
        color = part.scale_simple(1, 1, shared.GdkPixbuf.InterpType.TILES).get_pixels()[:3]
        return sum(color) / len(color)

    def darken(self, dark):
        self.gsettings("org.gnome.desktop.interface", "color-scheme", "prefer-dark" if dark else "default")

    def tab(self, number):
        place = self.wait(lambda: self.every("page tab", "Kudari")[number].place())
        left, top = self.corner()
        return left + place.x + place.width // 3, top + place.middle()[1]

    def turn(self, on):
        """Turns the extension on or off, as the program for the extensions of GNOME does."""
        self.gsettings("org.gnome.shell", "enabled-extensions", str([EXTENSION] if on else []))
        self.wait(lambda: self.shell("Main.layoutManager !== null") and self.is_on() == on)

    def is_on(self):
        return self.shell(f"Main.extensionManager.lookup({EXTENSION!r}).state === 1")

    def opens(self, more=""):
        self.turn(True)
        super().opens(more)


def first_start(test):
    """The welcome, the extension that it turns on, and the key of that."""
    test.start()
    welcome = test.becomes("the first start opens the window with the welcome", test.dialog, 30)
    choices = [control.name for control in test.every("switch", welcome.name)]
    test.check("the welcome offers the start with the session and the extension", len(set(choices)) == 2)
    test.check("the extension is still off", not test.is_on())
    test.keys(RETURN)
    test.becomes("the welcome is gone", lambda: not test.asks())
    test.becomes("the welcome turns the extension on", test.is_on)
    entries = test.work / "config/autostart"
    test.check("Kudari starts with the session", entries.is_dir() and any(entries.iterdir()))
    test.becomes("the terminal has the keyboard", lambda: test.find("terminal", state="focused"))
    test.becomes("the window is at the top of the screen, below the bar of GNOME", lambda: test.place()[1] == BAR)
    test.keys(F12)
    test.becomes("the key hides the window", lambda: not test.shows())
    test.keys(F12)
    test.becomes("the key shows the window", test.shows)


def touchpad(test):
    """The history scrolls on after two fingers left the touchpad, until they are back."""
    test.opens()
    test.run("many")
    test.wait(lambda: test.terminal().endswith("200\n$"))
    left, top, width, height = test.place()
    test.shell(f"kudariTest.move({left + width // 2}, {top + height // 3})")

    def first():
        lines = test.find("terminal").text().split()
        return int(lines[0]) if lines and lines[0].isdigit() else 200

    def swipe(rest):
        """How far the history is after two fingers moved up, which rest before they leave."""
        for _ in range(8):
            test.shell("kudariTest.scroll(-12)")
            time.sleep(0.01)
        time.sleep(rest)
        test.shell("kudariTest.scroll(0)")
        time.sleep(rest)
        return first()
    start = first()
    held = swipe(0.5)
    test.check(f"the history stays where the fingers held it, at {held} after {start}", 0 < start - held < 30)
    # A slow computer tells the place only after a part of the way.
    swipe(0)
    test.becomes(f"it scrolls on after a swipe from {held}", lambda: first() < held - (start - held) - 5)
    ends = test.wait(lambda: (first(), time.sleep(0.5))[0] == first() and first())
    test.check(f"it comes to rest {ends}", ends and ends > 1)


def extension(test):
    """What the extension does with the window and the key."""
    test.opens()
    x, y, width, height = test.becomes("the window is open", test.place)
    test.check("it has the size of the settings, in the middle",
               (y, width) == (BAR, 1152) and abs(x - 64) <= 1 and abs(height - (900 - BAR) // 2) <= 1)
    test.check("it is above the others and in no list of windows",
               test.shell("(() => { const window = kudariTest.actor('Kudari').meta_window; "
                          "return window.is_above() && window.skip_taskbar; })()"))
    test.spawn(["foot", "sh", "-c", "cat > other"], "foot", test.DISPLAY)
    test.wait(lambda: (test.home / "other").exists())
    test.becomes("another program gets the keyboard", lambda: not test.find("terminal", state="focused"))
    test.keys(F12)
    test.wait(lambda: not test.shows())
    test.keys(F12)
    test.becomes("the key opens the window with the keyboard", lambda: test.find("terminal", state="focused"))
    test.keys(F12)
    test.wait(lambda: not test.shows())

    def way():
        """How far above its place the window was, in the frames until it is there."""
        test.shell("kudariTest.watch()")
        test.keys(F12)
        test.wait(test.shows)
        test.wait(lambda: test.shell("kudariTest.ways.length > 9 && kudariTest.ways.at(-1) === 0"))
        ways = test.shell("kudariTest.unwatch()")
        test.keys(F12)
        test.wait(lambda: not test.shows())
        return ways
    # GNOME moves nothing on a machine that draws with the processor.
    test.shell("(imports.gi.St.Settings.get().uninhibit_animations(), 1)")
    ways = way()
    test.check("the window slides down", min(ways) < 0 and sorted(ways) == ways)
    schema = "org.gnome.desktop.a11y.interface"
    test.gsettings(schema, "reduced-motion", "reduce")
    motion = f"new imports.gi.Gio.Settings({{schema_id: '{schema}'}}).get_string('reduced-motion')"
    test.wait(lambda: test.shell(motion) == "reduce")
    ways = way()
    test.check("it does not for whoever wants less motion", ways and not any(ways))
    # The screen locks and opens again.
    test.again()
    test.wait(test.shows)
    test.turn(False)
    test.becomes("without the extension, the window is as any other",
                 lambda: not test.shell("kudariTest.actor('Kudari').meta_window.is_above()"))
    test.turn(True)
    test.becomes("it is above the others again with it",
                 lambda: test.shell("kudariTest.actor('Kudari').meta_window.is_above()"))
    test.kudari.terminate()
    test.wait(lambda: test.kudari.poll() is not None and not test.shows())
    test.keys(F12)
    test.becomes("the key starts Kudari", test.shows, 30)
    refused = subprocess.run(["gdbus", "call", "--session", "--dest", "io.github.marcjose.kudari.Shell", "--object-path",
                              "/io/github/marcjose/kudari/Shell", "--method", "io.github.marcjose.kudari.Shell.SetKey",
                              "F11"], capture_output=True, text=True, check=False).stderr
    test.check("nobody but Kudari may change the key", "AccessDenied" in refused)


def screens(test):
    """The window opens on the screen with the pointer."""
    test.opens()
    test.becomes("the window is on the first screen", lambda: 0 <= test.place()[0] < 1280)
    test.again()
    test.wait(lambda: not test.shows())
    test.shell("kudariTest.move(1900, 700)")
    test.keys(F12)
    test.becomes("it opens on the screen with the pointer", lambda: 1280 <= test.place()[0] < 2560)
    # GNOME has its bar only on the first one.
    test.becomes("and at the top of it", lambda: test.place()[1] == 0)
    test.keys(F12)
    test.wait(lambda: not test.shows())
    test.shell("kudariTest.move(640, 700)")
    test.keys(F12)
    test.becomes("and on the first one again", lambda: 0 <= test.place()[0] < 1280 and test.place()[1] == BAR)


if __name__ == "__main__":
    sys.exit(shared.main(__file__, Gnome, (first_start, extension, touchpad, screens)))
