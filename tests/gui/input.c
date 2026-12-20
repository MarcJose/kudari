// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// Sends pointer and key events to a desktop, for the tests in tests/gui and for the loads of
// tools/bench.sh that type and scroll. It is built with input_kwin.c or input_wlroots.c, which
// know how the desktop takes them.
//
//   input COMMAND..., with places in pixels of all screens together and keys by their codes:
//     move X Y
//     click X Y, rclick X Y and dbl X Y: the left button, the right one, and the left one twice
//     click2 X1 Y1 X2 Y2: a click at each place, as quickly as a double click
//     drag X1 Y1 X2 Y2
//     wheel X Y PIXELS [TIMES [AXIS]]: scrolls as a touchpad does; axis 1 is the horizontal one
//     notch X Y TURNS: turns the wheel, up if negative
//     scroll X Y PIXELS COUNT GAP: scrolls COUNT times, GAP milliseconds apart
//     key CODE...: presses the keys one after the other and lets them go
//     type CODE COUNT GAP: presses a key COUNT times, GAP milliseconds apart, and prints the
//       time of each press once the desktop has passed it on
//     chord CODE...: as `key` without a pause, and prints the time of the last press
//     stay X Y: goes there and keeps the devices connected until it is stopped
#include "input.h"

#include <linux/input-event-codes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static struct wl_display *display;

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
    (void)data;
    input_global(registry, name, interface, version);
}
static void global_remove(void *data, struct wl_registry *registry, uint32_t name)
{
    (void)data;
    (void)registry;
    (void)name;
}
static const struct wl_registry_listener listener = {global, global_remove};

// Seconds on the monotonic clock, which the bench times its loads on.
static double now(void)
{
    struct timespec moment;
    clock_gettime(CLOCK_MONOTONIC, &moment);
    return (double)moment.tv_sec + (double)moment.tv_nsec / 1e9;
}

// Waits until the desktop has what was sent, and then some milliseconds.
static void sent(int milliseconds)
{
    wl_display_roundtrip(display);
    if (milliseconds > 0)
        usleep((useconds_t)milliseconds * 1000);
}

static void move(double x, double y, int milliseconds)
{
    input_move(x, y);
    sent(milliseconds);
}

static void click(uint32_t button, int times)
{
    for (int i = 0; i < times; ++i) {
        input_button(button, 1);
        sent(40);
        input_button(button, 0);
        sent(40);
    }
}

static void print_time(void)
{
    printf("%.6f\n", now());
    fflush(stdout);
}

// What COMMAND does with its numbers; 0 if there is no such command with so many.
static int run(const char *command, int count, char **numbers)
{
    const double x = count > 0 ? atof(numbers[0]) : 0, y = count > 1 ? atof(numbers[1]) : 0;
    if (!strcmp(command, "move") && count == 2) {
        move(x, y, 150);
    } else if (!strcmp(command, "click") && count == 2) {
        move(x, y, 150);
        click(BTN_LEFT, 1);
    } else if (!strcmp(command, "rclick") && count == 2) {
        move(x, y, 150);
        click(BTN_RIGHT, 1);
    } else if (!strcmp(command, "dbl") && count == 2) {
        move(x, y, 150);
        click(BTN_LEFT, 2);
    } else if (!strcmp(command, "click2") && count == 4) {
        move(x, y, 40);
        click(BTN_LEFT, 1);
        move(atof(numbers[2]), atof(numbers[3]), 40);
        click(BTN_LEFT, 1);
    } else if (!strcmp(command, "drag") && count == 4) {
        const double to_x = atof(numbers[2]), to_y = atof(numbers[3]);
        move(x, y, 150);
        input_button(BTN_LEFT, 1);
        sent(80);
        for (int i = 1; i <= 20; ++i)
            move(x + (to_x - x) * i / 20, y + (to_y - y) * i / 20, 25);
        input_button(BTN_LEFT, 0);
        sent(80);
    } else if (!strcmp(command, "wheel") && count >= 3) {
        const int times = count > 3 ? atoi(numbers[3]) : 1;
        move(x, y, 150);
        for (int i = 0; i < times; ++i) {
            input_axis(count > 4 ? (uint32_t)atoi(numbers[4]) : 0, atof(numbers[2]));
            sent(100);
        }
    } else if (!strcmp(command, "notch") && count == 3) {
        const int turns = atoi(numbers[2]);
        move(x, y, 150);
        for (int i = 0; i < abs(turns); ++i) {
            input_notch(turns > 0);
            sent(80);
        }
    } else if (!strcmp(command, "scroll") && count == 5) {
        move(x, y, 0);
        for (int i = 0; i < atoi(numbers[3]); ++i) {
            input_axis(0, atof(numbers[2]));
            sent(0);
            usleep((useconds_t)atoi(numbers[4]) * 1000);
        }
    } else if (!strcmp(command, "key") && count > 0) {
        for (int i = 0; i < count; ++i) {
            input_key((uint32_t)atoi(numbers[i]), 1);
            sent(30);
        }
        for (int i = count - 1; i >= 0; --i) {
            input_key((uint32_t)atoi(numbers[i]), 0);
            sent(30);
        }
    } else if (!strcmp(command, "type") && count == 3) {
        const uint32_t code = (uint32_t)atoi(numbers[0]);
        for (int i = 0; i < atoi(numbers[1]); ++i) {
            input_key(code, 1);
            sent(0);
            print_time();
            input_key(code, 0);
            sent(atoi(numbers[2]));
        }
    } else if (!strcmp(command, "chord") && count > 0) {
        for (int i = 0; i < count; ++i) {
            input_key((uint32_t)atoi(numbers[i]), 1);
            sent(0);
        }
        print_time();
        for (int i = count - 1; i >= 0; --i) {
            input_key((uint32_t)atoi(numbers[i]), 0);
            sent(0);
        }
    } else if (!strcmp(command, "stay") && count == 2) {
        // The first motion tells the desktop of the new pointer, which some do not pass on.
        move(x, y, 50);
        move(x, y, 0);
        pause();
    } else {
        return 0;
    }
    return 1;
}

int main(int argc, char **argv)
{
    display = wl_display_connect(NULL);
    if (!display) {
        fprintf(stderr, "no display\n");
        return 2;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, NULL);
    wl_display_roundtrip(display);
    if (!input_ready(display))
        return 3;
    if (argc < 2 || !run(argv[1], argc - 2, argv + 2)) {
        fprintf(stderr, "no such command, or not with so many numbers\n");
        return 4;
    }
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
