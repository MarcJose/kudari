// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// What the Windows front end needs of Windows and of Qt beyond the shared parts, for
// `src/win.rs`. Without Windows, the global shortcut does nothing, so that the front end
// can be tried out elsewhere.
#pragma once

#include <QString>

bool rk_win_claim_instance(const QString &name);
void rk_win_pass_foreground(const QString &name);
bool rk_win_register_hotkey(const QString &sequence);
bool rk_win_hotkey_supported(const QString &sequence);
void rk_win_setup_tray(const QString &toggleText);
void rk_win_set_tray_hint(const QString &hint);
void rk_win_set_tray_visible(bool visible);
void rk_win_notify(const QString &title, const QString &text, const QString &event);
int rk_win_autostart();
bool rk_win_set_autostart(bool enabled);
void rk_win_screenshot_later(const QString &path, int delay);
void rk_win_prepare_translucency();
void rk_win_shorten_frame_queue();
void rk_win_use_style();
void rk_win_load_qt_texts(const QString &language);
void rk_win_set_color_scheme(const QString &scheme);
void rk_win_harden_dll_search();
void rk_win_attach_console();
void rk_win_watch_theme();
void rk_win_keep_altgr();
void rk_win_set_backdrop(bool blurred);
bool rk_win_animations_enabled();
