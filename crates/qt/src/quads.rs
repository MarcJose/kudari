// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The frames of a terminal as geometry for the C++ side, which keeps it with the node of the
//! terminal in the scene graph and uploads what changed. While a frame is painted for the
//! graphics card, the thread that paints holds it, for the Rust side to build the frame in it.

use std::cell::RefCell;

use kudari_core::atlas::Area;
use kudari_core::quads::{Layer, Quads};

use crate::qt::ffi::RkArea;

#[derive(Default)]
pub struct RkQuads(Quads);

thread_local! {
    static LENT: RefCell<Option<Box<RkQuads>>> = const { RefCell::new(None) };
}

/// Runs `work` with the geometry of the frame painted now; nothing where that goes to an image.
pub fn with<R>(work: impl FnOnce(&mut Quads) -> R) -> Option<R> {
    LENT.with_borrow_mut(|lent| lent.as_mut().map(|quads| work(&mut quads.0)))
}

/// Whether the frame painted now goes to the graphics card.
pub fn lent() -> bool {
    LENT.with_borrow(Option::is_some)
}

pub fn rk_new_quads() -> Box<RkQuads> {
    Box::default()
}

pub fn rk_lend_quads(quads: Box<RkQuads>) {
    LENT.set(Some(quads));
}

pub fn rk_take_quads() -> Box<RkQuads> {
    LENT.take().unwrap_or_default()
}

impl RkQuads {
    pub fn begin(&mut self, ratio: f64, most: i32) {
        self.0.begin(ratio, most.max(0) as u32);
    }

    pub fn keeps(&self) -> bool {
        self.0.keeps()
    }

    pub fn whole(&mut self) {
        self.0.whole();
    }

    pub fn is_whole(&self) -> bool {
        self.0.is_whole()
    }

    pub fn finish(&mut self) -> bool {
        self.0.finish()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn bands(&self, layer: usize) -> usize {
        Layer::ALL.get(layer).map_or(0, |layer| self.0.bands(*layer))
    }

    pub fn room(&self, layer: usize, band: usize, room: i32) -> i32 {
        Layer::ALL
            .get(layer)
            .and_then(|layer| self.0.room(*layer, band, room.max(0) as usize))
            .map_or(-1, |room| room as i32)
    }

    pub fn write(&mut self, layer: usize, band: usize, buffer: &mut [u32], anew: bool) {
        if let Some(layer) = Layer::ALL.get(layer) {
            self.0.write(*layer, band, buffer, anew);
        }
    }

    pub fn side(&self) -> i32 {
        self.0.atlas().side() as i32
    }

    pub fn pixels(&self) -> &[u32] {
        self.0.atlas().pixels()
    }

    pub fn take_fresh(&mut self, all: bool) -> RkArea {
        let fresh = self.0.atlas_mut().take_fresh();
        area(if all {
            self.0.atlas().all()
        } else {
            fresh.unwrap_or_default()
        })
    }

    pub fn badge_area(&self) -> RkArea {
        area(self.0.badge_area())
    }

    pub fn take_badge(&mut self) -> Vec<u32> {
        self.0.take_badge().unwrap_or_default()
    }
}

pub fn area(area: Area) -> RkArea {
    RkArea {
        x: area.left as i32,
        y: area.top as i32,
        width: area.width as i32,
        height: area.height as i32,
    }
}
