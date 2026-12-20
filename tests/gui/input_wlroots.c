// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// Input for the desktops with the virtual pointer and the virtual keyboard of wlroots, such as
// Sway and labwc. KUDARI_INPUT_AREA is the size of all screens together, as 1280x800.
#define _GNU_SOURCE
#include "input.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>
#include "virtual-keyboard-client.h"
#include "virtual-pointer-client.h"

// The protocol takes whole numbers: hundredths of a pixel.
enum { FINE = 100 };

static struct zwlr_virtual_pointer_manager_v1 *pointers;
static struct zwp_virtual_keyboard_manager_v1 *keyboards;
static struct wl_seat *seat;
static struct zwlr_virtual_pointer_v1 *pointer;
static struct zwp_virtual_keyboard_v1 *keyboard;
static struct xkb_state *keys;
static unsigned width, height;

void input_global(struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
    (void)version;
    if (!strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name))
        pointers = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
    else if (!strcmp(interface, zwp_virtual_keyboard_manager_v1_interface.name))
        keyboards = wl_registry_bind(registry, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
    else if (!strcmp(interface, wl_seat_interface.name) && !seat)
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
}

static uint32_t now(void)
{
    struct timespec moment;
    clock_gettime(CLOCK_MONOTONIC, &moment);
    return (uint32_t)(moment.tv_sec * 1000 + moment.tv_nsec / 1000000);
}

// The keyboard has the layout of the United States, whose codes the tests send.
static int make_keyboard(void)
{
    const struct xkb_rule_names names = {.layout = "us"};
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    struct xkb_keymap *keymap = context ? xkb_keymap_new_from_names(context, &names, XKB_KEYMAP_COMPILE_NO_FLAGS) : NULL;
    char *text = keymap ? xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1) : NULL;
    if (!text)
        return 0;
    const size_t size = strlen(text) + 1;
    const int file = memfd_create("keymap", MFD_CLOEXEC);
    if (file < 0 || write(file, text, size) != (ssize_t)size)
        return 0;
    keyboard = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(keyboards, seat);
    zwp_virtual_keyboard_v1_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, file, (uint32_t)size);
    keys = xkb_state_new(keymap);
    free(text);
    return keys != NULL;
}

int input_ready(struct wl_display *display)
{
    const char *area = getenv("KUDARI_INPUT_AREA");
    if (!area || sscanf(area, "%ux%u", &width, &height) != 2) {
        fprintf(stderr, "KUDARI_INPUT_AREA is not the size of the screens\n");
        return 0;
    }
    if (!pointers || !keyboards || !seat) {
        fprintf(stderr, "no virtual pointer and keyboard offered\n");
        return 0;
    }
    pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(pointers, NULL);
    if (!make_keyboard()) {
        fprintf(stderr, "could not make a keyboard\n");
        return 0;
    }
    wl_display_roundtrip(display);
    return 1;
}

void input_move(double x, double y)
{
    zwlr_virtual_pointer_v1_motion_absolute(pointer, now(), (uint32_t)(x * FINE), (uint32_t)(y * FINE), width * FINE, height * FINE);
    zwlr_virtual_pointer_v1_frame(pointer);
}

void input_button(uint32_t code, int pressed)
{
    zwlr_virtual_pointer_v1_button(pointer, now(), code, pressed ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
    zwlr_virtual_pointer_v1_frame(pointer);
}

void input_axis(uint32_t axis, double value)
{
    zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_CONTINUOUS);
    zwlr_virtual_pointer_v1_axis(pointer, now(), axis, wl_fixed_from_double(value));
    zwlr_virtual_pointer_v1_frame(pointer);
}

void input_notch(int down)
{
    const int step = down ? 1 : -1;
    zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
    zwlr_virtual_pointer_v1_axis_discrete(pointer, now(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_int(15 * step), step);
    zwlr_virtual_pointer_v1_frame(pointer);
}

void input_key(uint32_t code, int pressed)
{
    zwp_virtual_keyboard_v1_key(keyboard, now(), code, pressed ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED);
    // Codes of X11 are 8 higher. The desktop learns the modifiers only if it is told.
    xkb_state_update_key(keys, code + 8, pressed ? XKB_KEY_DOWN : XKB_KEY_UP);
    zwp_virtual_keyboard_v1_modifiers(keyboard, xkb_state_serialize_mods(keys, XKB_STATE_MODS_DEPRESSED),
        xkb_state_serialize_mods(keys, XKB_STATE_MODS_LATCHED), xkb_state_serialize_mods(keys, XKB_STATE_MODS_LOCKED),
        xkb_state_serialize_layout(keys, XKB_STATE_LAYOUT_EFFECTIVE));
}
