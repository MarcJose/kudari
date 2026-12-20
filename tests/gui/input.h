// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// What a desktop has to offer for input.c: one file for each way to send input to a desktop.
#pragma once

#include <stdint.h>
#include <wayland-client.h>

// Binds what is needed, if the desktop offers it: called for each global.
void input_global(struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version);
// Gets ready once all globals are known. Says why on stderr and returns 0 if it cannot.
int input_ready(struct wl_display *display);
// Moves the pointer, in pixels of all screens together.
void input_move(double x, double y);
// Presses or lets go of a button, by its code in linux/input-event-codes.h.
void input_button(uint32_t code, int pressed);
// Scrolls by pixels, as a touchpad does. Axis 0 is the vertical one, 1 the horizontal one.
void input_axis(uint32_t axis, double value);
// Turns the wheel by one notch, down or up.
void input_notch(int down);
// Presses or lets go of a key, by its code.
void input_key(uint32_t code, int pressed);
