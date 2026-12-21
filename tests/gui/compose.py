#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""An input method of IBus for the GUI test on GNOME, as those for Chinese and Japanese are: it shows what
was typed as a draft, and Space makes the text of it. IBus starts it.

    compose.py              runs it
    compose.py DIRECTORY    writes the file there that tells IBus of it"""

import sys
from pathlib import Path

import gi

gi.require_version("IBus", "1.0")
from gi.repository import GLib, IBus

NAME, SERVICE = "kudari-test", "org.freedesktop.IBus.KudariTest"
TEXT = "你好"
COMPONENT = """<component>
<name>{service}</name><description>Test</description><version>1</version><license>MIT</license><author>Kudari</author>
<exec>{program}</exec><textdomain>kudari</textdomain>
<engines><engine><name>{name}</name><longname>Test</longname><language>zh</language><license>MIT</license>
<author>Kudari</author><layout>us</layout><rank>0</rank></engine></engines>
</component>
"""


class Engine(IBus.Engine):
    """What composes the text."""

    __gtype_name__ = "KudariTestEngine"
    draft = ""

    def do_process_key_event(self, key, _code, state):
        if state & (IBus.ModifierType.RELEASE_MASK | IBus.ModifierType.CONTROL_MASK):
            return False
        if self.draft and key == IBus.KEY_space:
            self.draft = ""
            self.show()
            self.commit_text(IBus.Text.new_from_string(TEXT))
            return True
        if IBus.KEY_a <= key <= IBus.KEY_z:
            self.draft += chr(key)
            self.show()
            return True
        return False

    def show(self):
        text = IBus.Text.new_from_string(self.draft)
        self.update_preedit_text(text, len(self.draft), bool(self.draft))


def main():
    if len(sys.argv) > 1:
        text = COMPONENT.format(service=SERVICE, name=NAME, program=Path(__file__).resolve())
        (Path(sys.argv[1]) / "kudari-test.xml").write_text(text, encoding="utf-8")
        return
    IBus.init()
    bus, loop = IBus.Bus(), GLib.MainLoop()
    bus.connect("disconnected", lambda _: loop.quit())
    factory = IBus.Factory.new(bus.get_connection())
    factory.add_engine(NAME, Engine)
    bus.request_name(SERVICE, 0)
    loop.run()


if __name__ == "__main__":
    main()
