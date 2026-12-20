// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// Input for KWin, through its fake input protocol. KWin allows it to a program that a desktop
// file names.
#include "input.h"

#include <stdio.h>
#include <string.h>
#include "fake-input-client.h"

static struct org_kde_kwin_fake_input *fake;

void input_global(struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
    if (!strcmp(interface, "org_kde_kwin_fake_input"))
        fake = wl_registry_bind(registry, name, &org_kde_kwin_fake_input_interface, version < 4 ? version : 4);
}

int input_ready(struct wl_display *display)
{
    (void)display;
    if (!fake) {
        fprintf(stderr, "fake input not offered\n");
        return 0;
    }
    org_kde_kwin_fake_input_authenticate(fake, "kudari-test", "test");
    return 1;
}

void input_move(double x, double y)
{
    org_kde_kwin_fake_input_pointer_motion_absolute(fake, wl_fixed_from_double(x), wl_fixed_from_double(y));
}

void input_button(uint32_t code, int pressed)
{
    org_kde_kwin_fake_input_button(fake, code, pressed ? 1 : 0);
}

void input_axis(uint32_t axis, double value)
{
    org_kde_kwin_fake_input_axis(fake, axis, wl_fixed_from_double(value));
}

void input_notch(int down)
{
    input_axis(0, down ? 15 : -15);
}

void input_key(uint32_t code, int pressed)
{
    org_kde_kwin_fake_input_keyboard_key(fake, code, pressed ? 1 : 0);
}
