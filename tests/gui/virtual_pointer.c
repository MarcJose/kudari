// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// Moves the pointer and uses its buttons and its wheel through the virtual pointer of the
// wlroots protocols, for tests/gui/other-desktops.sh. Plasma has fake_input.c for that.
//
//   pointer WIDTH HEIGHT COMMAND..., where all screens together are WIDTH by HEIGHT:
//     move X Y
//     click X Y BUTTON TIMES
//     drag X1 Y1 X2 Y2
//     wheel X Y TURNS, which scrolls up if it is negative
//     stay X Y, which keeps the pointer connected until it is stopped, as a mouse is
#include <linux/input-event-codes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "virtual-pointer-client.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;
static struct zwlr_virtual_pointer_v1 *pointer;
static struct wl_display *display;
static uint32_t width, height;

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
    (void)data;
    (void)version;
    if (!strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name))
        manager = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
}
static void global_remove(void *data, struct wl_registry *registry, uint32_t name)
{
    (void)data;
    (void)registry;
    (void)name;
}
static const struct wl_registry_listener listener = {global, global_remove};

static uint32_t now(void)
{
    struct timespec moment;
    clock_gettime(CLOCK_MONOTONIC, &moment);
    return (uint32_t)(moment.tv_sec * 1000 + moment.tv_nsec / 1000000);
}

static void send(int milliseconds)
{
    zwlr_virtual_pointer_v1_frame(pointer);
    wl_display_roundtrip(display);
    usleep((useconds_t)milliseconds * 1000);
}

static void move(double x, double y, int milliseconds)
{
    zwlr_virtual_pointer_v1_motion_absolute(pointer, now(), (uint32_t)x, (uint32_t)y, width, height);
    send(milliseconds);
}

static void button(uint32_t code, int pressed, int milliseconds)
{
    zwlr_virtual_pointer_v1_button(pointer, now(), code, pressed ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
    send(milliseconds);
}

int main(int argc, char **argv)
{
    if (argc < 6)
        return 2;
    display = wl_display_connect(NULL);
    if (!display) {
        fprintf(stderr, "no display\n");
        return 2;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, NULL);
    wl_display_roundtrip(display);
    if (!manager) {
        fprintf(stderr, "no virtual pointer\n");
        return 3;
    }
    pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    width = (uint32_t)atoi(argv[1]);
    height = (uint32_t)atoi(argv[2]);
    const char *command = argv[3];
    const double x = atof(argv[4]), y = atof(argv[5]);
    // The first motion tells the desktop of the new pointer, which some do not pass on.
    move(x, y, 50);
    move(x, y, 100);
    if (!strcmp(command, "stay")) {
        pause();
    } else if (!strcmp(command, "click") && argc > 7) {
        for (int i = 0; i < atoi(argv[7]); ++i) {
            button((uint32_t)atoi(argv[6]), 1, 40);
            button((uint32_t)atoi(argv[6]), 0, 40);
        }
    } else if (!strcmp(command, "drag") && argc > 7) {
        button(BTN_LEFT, 1, 80);
        for (int i = 1; i <= 20; ++i)
            move(x + (atof(argv[6]) - x) * i / 20, y + (atof(argv[7]) - y) * i / 20, 25);
        button(BTN_LEFT, 0, 80);
    } else if (!strcmp(command, "wheel") && argc > 6) {
        const int turns = atoi(argv[6]), step = turns < 0 ? -1 : 1;
        for (int i = 0; i != turns; i += step) {
            zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
            zwlr_virtual_pointer_v1_axis_discrete(pointer, now(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_int(15 * step), step);
            send(80);
        }
    }
    // The device goes with the connection, and a desktop drops what it did not pass on yet.
    usleep(100000);
    zwlr_virtual_pointer_v1_destroy(pointer);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
