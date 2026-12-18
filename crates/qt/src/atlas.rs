// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The atlas of glyphs of a terminal for the C++ side, which keeps it with the node of the
//! terminal in the scene graph and uploads what changed in it. While a frame is collected, the
//! thread that paints holds it, for the Rust side to look up glyphs.

use std::cell::RefCell;

use kudari_core::atlas::{Area, Atlas, Shown};

use crate::qt::ffi::{RkArea, RkTile};

#[derive(Default)]
pub struct RkAtlas(Atlas);

thread_local! {
    static LENT: RefCell<Option<Box<RkAtlas>>> = const { RefCell::new(None) };
}

/// Runs `work` with the atlas of the frame collected now; nothing without one.
pub fn with<R>(work: impl FnOnce(&mut Atlas) -> R) -> Option<R> {
    LENT.with_borrow_mut(|lent| lent.as_mut().map(|atlas| work(&mut atlas.0)))
}

pub fn rk_new_atlas() -> Box<RkAtlas> {
    Box::default()
}

pub fn rk_lend_atlas(atlas: Box<RkAtlas>) {
    LENT.set(Some(atlas));
}

pub fn rk_take_atlas() -> Box<RkAtlas> {
    LENT.take().unwrap_or_default()
}

impl RkAtlas {
    pub fn begin(&mut self, ratio: f64, most: i32) {
        self.0.begin(ratio, most.max(0) as u32);
    }

    pub fn side(&self) -> i32 {
        self.0.side() as i32
    }

    pub fn generation(&self) -> u64 {
        self.0.generation()
    }

    pub fn pixels(&self) -> &[u32] {
        self.0.pixels()
    }

    /// What changed since the last call, or all of it; empty where nothing did.
    pub fn take_fresh(&mut self, all: bool) -> RkArea {
        let fresh = self.0.take_fresh();
        area(if all { self.0.all() } else { fresh.unwrap_or_default() })
    }
}

fn area(area: Area) -> RkArea {
    RkArea {
        x: area.left as i32,
        y: area.top as i32,
        width: area.width as i32,
        height: area.height as i32,
    }
}

/// What shows of a glyph or a text over the color `behind`, for `rk_collect_tiles`; `corrects`
/// says whether its font has the brightness of its text corrected.
pub fn tile(shown: Shown, behind: u32, corrects: bool) -> RkTile {
    RkTile {
        source: area(shown.area),
        x: shown.corner.0,
        y: shown.corner.1,
        own_colors: shown.own_colors,
        corrected: corrects && behind != 0,
        behind,
    }
}
