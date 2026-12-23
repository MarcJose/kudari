// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The part of Kudari that depends on no user interface and no platform. The front ends,
//! today the one for KDE Plasma, build on it; see `docs/architecture.md`.

// The settings table in `Settings::to_config_json` exceeds the default macro depth.
#![recursion_limit = "512"]

pub mod actions;
pub mod agent;
pub mod app;
pub mod atlas;
#[cfg(unix)]
pub mod autostart;
pub mod badge;
pub mod callers;
pub mod canvas;
pub mod color_names;
pub mod colors;
pub mod command;
pub mod dialogs;
pub mod driver;
pub mod dropped;
pub mod file_looks;
pub mod finder;
pub mod fonts;
pub mod frames;
#[cfg(any(test, feature = "fuzz"))]
pub mod fuzz;
pub mod gettext;
pub mod handoff;
pub mod i18n;
pub mod ini;
pub mod input;
pub mod keytab;
pub mod linedraw;
pub mod links;
pub mod look;
pub mod marks;
pub mod mcp;
pub mod memory;
pub mod menus;
pub mod mounts;
pub mod new_output;
pub mod options;
pub mod pacing;
pub mod pages;
pub mod paint;
pub mod pane;
pub mod panics;
pub mod paper;
pub mod pipe;
pub mod preferences;
pub mod process;
pub mod quads;
#[cfg(test)]
mod random_states;
pub mod reader;
pub mod remote;
pub mod render;
pub mod runner;
pub mod screen;
pub mod screen_text;
pub mod scripted;
pub mod search;
pub mod services;
pub mod sessions;
pub mod settings;
pub mod shells;
pub mod shortcuts;
#[cfg(unix)]
pub mod start;
#[cfg(unix)]
pub mod starter;
pub mod stats;
pub mod surface;
pub mod tabs;
pub mod terminal;
pub mod theme;
pub mod timing;
pub mod title;
pub mod transfer;
#[cfg(test)]
mod upstream_tests;
pub mod view;
pub mod welcome;
