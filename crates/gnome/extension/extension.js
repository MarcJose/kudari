// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// GNOME lets no program place its window or take a key from anywhere. This does both for Kudari and
// nothing else: Kudari says over D-Bus where its window belongs, and nobody else may. The key works also before Kudari runs, and then starts it.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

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

Gio._promisify(Gio.DBusConnection.prototype, 'call');

// How long the window takes to slide down, in milliseconds.
const DOWN = 200;

export default class Kudari extends Extension {
    enable() {
        // Where each window belongs, by its owner and path.
        this._places = new Map();
        // The windows that GNOME has, but does not show yet.
        this._opening = new Set();
        // The windows that are open and placed.
        this._windows = new Set();

        this._settings = this.getSettings();
        // GNOME Shell itself reads this only from version 51 on.
        this._motion = new Gio.Settings({schema_id: 'org.gnome.desktop.a11y.interface'});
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
        this._motion = null;
        for (const window of this._windows) {
            window.disconnectObject(this);
            window.unmake_above();
            window.unstick();
            window.show_in_window_list();
        }
        for (const window of this._opening)
            window.disconnectObject(this);
        this._windows = null;
        this._opening = null;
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
        this._serve(invocation, (sender, pid) => {
            const place = {sender, pid, path, area, above};
            const window = this._find(place);
            if (window && !this._opening.has(window))
                this._put(window, place);
            else
                this._places.set(`${sender}${path}`, place);
            return null;
        });
    }

    FocusAsync([path], invocation) {
        this._serve(invocation, (sender, pid) => {
            const window = this._find({sender, pid, path});
            if (window)
                Main.activateWindow(window);
            return null;
        });
    }

    Key() {
        return this._settings.get_strv('toggle')[0] ?? '';
    }

    SetKeyAsync([key], invocation) {
        this._serve(invocation, () => new GLib.Variant('(b)', [this._setKey(key)]));
    }

    _setKey(key) {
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

    // Does what Kudari asks for. No other program may put its windows above all others, take the
    // keyboard or change the key.
    async _serve(invocation, act) {
        const ask = async (method, name) => {
            const answer = await Gio.DBus.session.call('org.freedesktop.DBus', '/org/freedesktop/DBus',
                'org.freedesktop.DBus', method, new GLib.Variant('(s)', [name]), null,
                Gio.DBusCallFlags.NONE, -1, null);
            return answer.deepUnpack()[0];
        };
        const sender = invocation.get_sender();
        try {
            const [owner, pid] = await Promise.all([
                ask('GetNameOwner', KUDARI), ask('GetConnectionUnixProcessID', sender)]);
            // The extension may have been turned off meanwhile.
            if (owner === sender && this._object) {
                invocation.return_value(act(sender, pid));
                return;
            }
        } catch (error) {
            console.debug(`Kudari: ${error.message}`);
        }
        invocation.return_dbus_error('org.freedesktop.DBus.Error.AccessDenied', 'Only for Kudari');
    }

    _find(place) {
        return global.get_window_actors().map(actor => actor.meta_window).find(window => this._isAt(window, place));
    }

    // A program can give its window any name, but not the process of another.
    _isAt(window, {sender, pid, path}) {
        return window.gtk_unique_bus_name === sender && window.gtk_window_object_path === path &&
            window.get_pid() === pid;
    }

    _changed() {
        this._object.emit_signal('Changed', null);
    }

    _toggle() {
        const action = new GLib.Variant('(sava{sv})', ['toggle', [], {}]);
        const path = `/${KUDARI.replaceAll('.', '/')}`;
        // Without an answer, it does not run yet.
        Gio.DBus.session.call(KUDARI, path, 'org.freedesktop.Application', 'ActivateAction', action, null,
            Gio.DBusCallFlags.NO_AUTO_START, -1, null)
            .catch(() => Shell.AppSystem.get_default().lookup_app(`${KUDARI}.desktop`)?.activate());
    }

    _opened(window) {
        const placeOf = () => {
            const place = this._places.get(`${window.gtk_unique_bus_name}${window.gtk_window_object_path}`);
            return place && this._isAt(window, place) ? place : null;
        };
        this._opening.add(window);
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
                this._opening.delete(window);
                const place = placeOf();
                if (!place)
                    return;
                this._places.delete(`${place.sender}${place.path}`);
                this._put(window, place);
                Main.activateWindow(window);
                if (this._slides(...place.area))
                    this._slideDown(window);
            },
            'unmanaged', () => this._opening.delete(window), this);
    }

    _put(window, {area: [x, y, width, height], above}) {
        if (!this._windows.has(window)) {
            this._windows.add(window);
            window.connectObject('unmanaged', () => this._windows.delete(window), this);
            window.get_compositor_private()._kudari = true;
            window.hide_from_window_list();
            window.stick();
        }
        // Both also bring the window in front of all others, as over the settings of Kudari.
        if (above && !window.is_above())
            window.make_above();
        else if (!above && window.is_above())
            window.unmake_above();
        // One that fills the screen comes back to this place.
        window.move_resize_frame(false, x, y, width, height);
    }

    // Whether a window at this place slides. Whoever wants less motion gets the fading of GNOME, and
    // so does a window below another screen, which it would cross.
    _slides(left, top, width) {
        const crosses = Main.layoutManager.monitors.some(({x, y, width: wide, height}) =>
            y + height <= top && x < left + width && x + wide > left);
        return !crosses && this._motion.get_string('reduced-motion') !== 'reduce';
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
