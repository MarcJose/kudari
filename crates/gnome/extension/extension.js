// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// GNOME lets no program place its window or take a key from anywhere. This does both for Kudari and
// nothing else: Kudari says over D-Bus where its window belongs, and a program can only place
// windows of its own. The key works also before Kudari runs, and then starts it.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const KUDARI = 'io.github.marcjose.kudari.gnome';
const NAME = 'io.github.marcjose.kudari.Shell';
const PATH = '/io/github/marcjose/kudari/Shell';
const INTERFACE = `
<node>
  <interface name="${NAME}">
    <!-- The free area of each of the screens, by the names of their connectors, and which of them
         has the pointer, or -1. A screen that GNOME does not know has none. -->
    <method name="Areas">
      <arg name="connectors" type="as" direction="in"/>
      <arg name="areas" type="a(iiii)" direction="out"/>
      <arg name="current" type="i" direction="out"/>
    </method>
    <!-- Where the window of the caller belongs, by the path that GTK gives it: at once if it is
         open, else as it opens. Then it slides down and gets the keyboard. -->
    <method name="Place">
      <arg name="window" type="s" direction="in"/>
      <arg name="area" type="(iiii)" direction="in"/>
      <arg name="above" type="b" direction="in"/>
    </method>
    <!-- Gives the keyboard to the window of the caller, which is open. -->
    <method name="Focus">
      <arg name="window" type="s" direction="in"/>
    </method>
    <!-- The key that opens and closes the window, as GTK writes it, or nothing. -->
    <method name="Key">
      <arg name="key" type="s" direction="out"/>
    </method>
    <!-- Takes another key. False if something else has it, and then the one before stays. -->
    <method name="SetKey">
      <arg name="key" type="s" direction="in"/>
      <arg name="taken" type="b" direction="out"/>
    </method>
    <!-- The screens or their free areas are others now. -->
    <signal name="Changed"/>
  </interface>
</node>`;

// How long the window takes to slide down, in milliseconds.
const DOWN = 200;

export default class Kudari extends Extension {
    enable() {
        // Where each window belongs, by its owner and path.
        this._places = new Map();
        // The windows that are open and placed.
        this._windows = new Set();

        this._settings = this.getSettings();
        Main.wm.addKeybinding('toggle', this._settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
            Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW, () => this._toggle());

        global.display.connectObject(
            'window-created', (_display, window) => this._opened(window),
            'workareas-changed', () => this._changed(), this);
        global.window_manager.connectObject(
            'destroy', (_manager, actor) => this._closed(actor), this);
        Main.layoutManager.connectObject(
            'monitors-changed', () => this._changed(), this);

        this._object = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._name = Gio.bus_own_name_on_connection(Gio.DBus.session, NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    // Also as the screen locks: Kudari places its window again once the name is back.
    disable() {
        Gio.bus_unown_name(this._name);
        this._object.unexport();
        this._object = null;
        Main.layoutManager.disconnectObject(this);
        global.window_manager.disconnectObject(this);
        global.display.disconnectObject(this);
        Main.wm.removeKeybinding('toggle');
        this._settings = null;
        for (const window of this._windows) {
            window.disconnectObject(this);
            window.unmake_above();
            window.unstick();
            window.show_in_window_list();
        }
        this._windows = null;
        this._places = null;
    }

    Areas(connectors) {
        const manager = global.backend.get_monitor_manager();
        const monitors = connectors.map(connector => manager.get_monitor_for_connector(connector));
        const areas = monitors.map(monitor => {
            if (monitor < 0)
                return [0, 0, 0, 0];
            const {x, y, width, height} = Main.layoutManager.getWorkAreaForMonitor(monitor);
            return [x, y, width, height];
        });
        return [areas, monitors.indexOf(global.display.get_current_monitor())];
    }

    PlaceAsync([path, area, above], invocation) {
        const sender = invocation.get_sender();
        const place = {sender, path, area, above};
        const window = this._find(sender, path);
        if (window)
            this._put(window, place);
        else
            this._places.set(`${sender}${path}`, place);
        invocation.return_value(null);
    }

    FocusAsync([path], invocation) {
        const window = this._find(invocation.get_sender(), path);
        if (window)
            Main.activateWindow(window);
        invocation.return_value(null);
    }

    Key() {
        return this._settings.get_strv('toggle')[0] ?? '';
    }

    SetKey(key) {
        if (key !== '' && key !== this.Key()) {
            // GNOME gives nobody a key that is in use.
            const action = global.display.grab_accelerator(key, Meta.KeyBindingFlags.NONE);
            if (action === Meta.KeyBindingAction.NONE)
                return false;
            global.display.ungrab_accelerator(action);
        }
        this._settings.set_strv('toggle', key === '' ? [] : [key]);
        return true;
    }

    _find(sender, path) {
        return global.get_window_actors()
            .map(actor => actor.meta_window)
            .find(window => window.gtk_unique_bus_name === sender && window.gtk_window_object_path === path);
    }

    _changed() {
        this._object.emit_signal('Changed', null);
    }

    _toggle() {
        const action = new GLib.Variant('(sava{sv})', ['toggle', [], {}]);
        const path = `/${KUDARI.replaceAll('.', '/')}`;
        Gio.DBus.session.call(KUDARI, path, 'org.freedesktop.Application', 'ActivateAction', action, null,
            Gio.DBusCallFlags.NO_AUTO_START, -1, null, (bus, result) => {
                try {
                    bus.call_finish(result);
                } catch {
                    // It does not run yet.
                    Shell.AppSystem.get_default().lookup_app(`${KUDARI}.desktop`)?.activate();
                }
            });
    }

    _opened(window) {
        const placeOf = () => this._places.get(`${window.gtk_unique_bus_name}${window.gtk_window_object_path}`);
        window.connectObject(
            // The second of the two names. Kudari slides the window, so GNOME does not animate it.
            'notify::gtk-unique-bus-name', () => {
                const place = placeOf();
                if (place && this._slides(...place.area))
                    Main.wm.skipNextEffect(window.get_compositor_private());
            },
            // It has its size, but no frame shows it yet.
            'shown', () => {
                window.disconnectObject(this);
                const place = placeOf();
                if (!place)
                    return;
                this._places.delete(`${place.sender}${place.path}`);
                this._put(window, place);
                Main.activateWindow(window);
                if (this._slides(...place.area))
                    this._slideDown(window);
            }, this);
    }

    _put(window, {area: [x, y, width, height], above}) {
        if (!this._windows.has(window)) {
            this._windows.add(window);
            window.connectObject('unmanaged', () => this._windows.delete(window), this);
            window.get_compositor_private()._kudari = true;
            window.hide_from_window_list();
            window.stick();
        }
        if (above)
            window.make_above();
        else
            window.unmake_above();
        // One that fills the screen comes back to this place.
        window.move_resize_frame(false, x, y, width, height);
    }

    // Whether a window at this place slides. Whoever wants less motion gets the fading of GNOME, and
    // so does a window below another screen, which it would cross.
    _slides(left, top, width) {
        const crosses = Main.layoutManager.monitors.some(({x, y, width: wide, height}) =>
            y + height <= top && x < left + width && x + wide > left);
        return !crosses && St.Settings.get().reducedMotion !== St.ReducedMotion.REDUCE;
    }

    _slideDown(window) {
        const actor = window.get_compositor_private();
        actor.translation_y = -window.get_frame_rect().height;
        actor.ease({
            translation_y: 0,
            duration: DOWN,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
        });
    }

    // GNOME lets a window that closes shrink and fade, and then takes it away. This one keeps its
    // size and slides up meanwhile. Without animations, there is nothing to change.
    _closed(actor) {
        const {x, y, width, height} = actor.meta_window.get_frame_rect();
        const fade = actor._kudari && this._slides(x, y, width) && actor.get_transition('opacity');
        if (!fade)
            return;
        for (const [name, value] of [['opacity', 255], ['scale-x', 1], ['scale-y', 1]])
            actor.get_transition(name)?.set_to(value);
        actor.ease({
            translation_y: -height,
            duration: fade.duration,
            mode: Clutter.AnimationMode.EASE_IN_QUAD,
        });
    }
}
