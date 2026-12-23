// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// An input method for the GUI tests, as those for Chinese and Japanese are: for a line that it reads, it
// shows a draft where the focused program writes, and for the next one, it writes the text. It has to
// run before that program, as the desktop tells no later one what has the focus.
//
//   compose DRAFT TEXT

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wayland-client.h>

#include "input-method-client.h"

static struct wl_seat *seat;
static struct zwp_input_method_manager_v2 *manager;
static bool active, ready, refused;
// How often the desktop said that it is done, which each answer names.
static uint32_t serial;

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
    (void)data;
    (void)version;
    if (!strcmp(interface, wl_seat_interface.name))
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
    else if (!strcmp(interface, zwp_input_method_manager_v2_interface.name))
        manager = wl_registry_bind(registry, name, &zwp_input_method_manager_v2_interface, 1);
}
static void global_remove(void *data, struct wl_registry *registry, uint32_t name)
{
    (void)data;
    (void)registry;
    (void)name;
}
static const struct wl_registry_listener globals = {global, global_remove};

static void activate(void *data, struct zwp_input_method_v2 *method)
{
    (void)data;
    (void)method;
    active = true;
}
static void deactivate(void *data, struct zwp_input_method_v2 *method)
{
    (void)data;
    (void)method;
    active = ready = false;
}
static void surrounding_text(void *data, struct zwp_input_method_v2 *method, const char *text, uint32_t cursor,
                             uint32_t anchor)
{
    (void)data;
    (void)method;
    (void)text;
    (void)cursor;
    (void)anchor;
}
static void text_change_cause(void *data, struct zwp_input_method_v2 *method, uint32_t cause)
{
    (void)data;
    (void)method;
    (void)cause;
}
static void content_type(void *data, struct zwp_input_method_v2 *method, uint32_t hint, uint32_t purpose)
{
    (void)data;
    (void)method;
    (void)hint;
    (void)purpose;
}
static void done(void *data, struct zwp_input_method_v2 *method)
{
    (void)data;
    (void)method;
    ++serial;
    ready = active;
}
static void unavailable(void *data, struct zwp_input_method_v2 *method)
{
    (void)data;
    (void)method;
    refused = true;
}
static const struct zwp_input_method_v2_listener events = {
    activate, deactivate, surrounding_text, text_change_cause, content_type, done, unavailable,
};

int main(int argc, char **argv)
{
    struct wl_display *display = wl_display_connect(NULL);
    if (!display || argc != 3)
        return 2;
    wl_registry_add_listener(wl_display_get_registry(display), &globals, NULL);
    wl_display_roundtrip(display);
    if (!seat || !manager) {
        fprintf(stderr, "the desktop has no input methods\n");
        return 3;
    }
    struct zwp_input_method_v2 *method = zwp_input_method_manager_v2_get_input_method(manager, seat);
    zwp_input_method_v2_add_listener(method, &events, NULL);
    wl_display_roundtrip(display);
    if (refused) {
        fprintf(stderr, "there is another input method\n");
        return 4;
    }
    char line[8];
    for (bool draft = true; fgets(line, sizeof line, stdin); draft = !draft) {
        // Hears first where a program writes by now.
        wl_display_roundtrip(display);
        while (!ready) {
            if (wl_display_dispatch(display) < 0)
                return 5;
        }
        int end = (int)strlen(argv[1]);
        if (draft)
            zwp_input_method_v2_set_preedit_string(method, argv[1], end, end);
        else
            zwp_input_method_v2_commit_string(method, argv[2]);
        zwp_input_method_v2_commit(method, serial);
        wl_display_roundtrip(display);
    }
    wl_display_disconnect(display);
    return 0;
}
