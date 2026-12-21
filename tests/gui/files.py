#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""A window that lets the user drag the files named to it, as a file manager does."""

import sys

import gi

gi.require_version("Gdk", "4.0")
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Gio, GObject, Gtk  # noqa: E402


def show(program):
    files = Gdk.FileList.new_from_list([Gio.File.new_for_path(path) for path in sys.argv[1:]])
    source = Gtk.DragSource(actions=Gdk.DragAction.COPY)
    source.connect("prepare", lambda *_: Gdk.ContentProvider.new_for_value(GObject.Value(Gdk.FileList, files)))
    source.connect("drag-begin", lambda *_: print("drags", flush=True))
    window = Gtk.ApplicationWindow(application=program, title="Files", maximized=True)
    window.add_controller(source)
    window.connect("map", lambda _: print("shows", flush=True))
    window.present()


files = Gtk.Application(application_id="io.github.marcjose.files")
files.connect("activate", show)
files.run()
